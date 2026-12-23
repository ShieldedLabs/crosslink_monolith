// Additive validity-coverage wrapper. engine.qnt and its vote/lock guards are frozen.
module permissiveValidity {
  const Weights: int -> int
  const Faulty: Set[int]
  const MaxRound: int
  import engine(WEIGHTS = Weights, FAULTY = Faulty, MAX_ROUND = MaxRound,
    VALUES = Set(1, 2, 3), VALID = Set(1, 2)) as detail from "./engine"

  // Successful validation is sound; false negatives and unknown are unrestricted.
  pure def verdictOK(v: int, status: int): bool =
    status == 0 or status == 2 or (status == 1 and detail::VALID.contains(v))
  // core.rs:493-515: body identity resolves retained SLOT and PEND, not header authority.
  // VC has only already-valid value/round metadata in the frozen abstraction.
  pure def resolveBody(n: detail::Node, value: int, status: int): detail::Node =
    if (status != 1) n else { ...n,
      status: if (n.hasSlot and n.slot.value == value) 1 else n.status,
      pendingStatus: if (n.hasPending and n.pending.value == value) 1 else n.pendingStatus }

  action receive(p: int, packet: List[detail::Vote], h: detail::Header,
      present: bool, formA: bool, status: int): bool = {
    val n = detail::nodes.get(p)
    // Rust resolves before jump/merge. It never adopts an ineligible header here.
    val resolved = if (present) resolveBody(n, h.value, status) else n
    val merged = detail::mergePacket(p, resolved, packet)
    val updated = detail::mergeHeader(merged, h, present, formA, status)
    all {
      n.phase != detail::decided,
      packet.length() <= detail::members.size() + 1,
      detail::toSet(packet).forall(v => detail::signed.contains(v)),
      not(present) or (detail::headers.contains(h) and verdictOK(h.value, status)),
      not(formA) or (present and h.vr >= 0 and
        detail::quorum(detail::tupleSigners(detail::toSet(packet), h.vr, detail::prevote, h.value))),
      detail::nodes' = detail::nodes.set(p, updated),
      detail::signed' = if (updated.round > n.round)
        detail::signed.union(Set(detail::vote(p, updated.round, 0, detail::nil))) else detail::signed,
      detail::headers' = detail::headers,
    }
  }
  action deliverHeader(p: int, h: detail::Header, formA: bool, status: int): bool = {
    val vs = if (formA) detail::signed.filter(x => x.round == h.vr and
      x.kind == detail::prevote and x.value == h.value) else Set()
    receive(p, detail::toList(vs), h, true, formA, status)
  }
  action receiveDecision(p: int, h: detail::Header, status: int): bool = {
    val n = detail::nodes.get(p)
    // pin's existing-PEND early return resolves all matching bodies. With no
    // PEND, install reuses an exact retained SLOT; otherwise it installs fresh.
    val reused = n.hasSlot and n.slot == h
    val resolved = if (n.hasPending or reused) resolveBody(n, h.value, status) else n
    val updated = if (n.hasPending) resolved
      else { ...resolved, pending: h, hasPending: true,
        pendingStatus: if (reused) resolved.status else status }
    all {
      n.phase != detail::decided, detail::headers.contains(h),
      detail::certificate(h.round, detail::precommit, h.value), verdictOK(h.value, status),
      detail::nodes' = detail::nodes.set(p, updated),
      detail::signed' = detail::signed, detail::headers' = detail::headers,
    }
  }
  action validate(p: int, status: int): bool = {
    val n = detail::nodes.get(p)
    val updated = resolveBody({ ...n, status: status }, n.slot.value, status)
    all {
      // #521: an answer is yes (1) or no (2), never "unanswered" (0). Only
      // Valid is final; a no (or an unanswered install) may be asked again.
      n.phase != detail::decided, n.hasSlot, n.status != 1, status != 0,
      verdictOK(n.slot.value, status),
      detail::nodes' = detail::nodes.set(p, updated),
      detail::signed' = detail::signed, detail::headers' = detail::headers,
    }
  }
  action validatePending(p: int, status: int): bool = {
    val n = detail::nodes.get(p)
    val updated = resolveBody({ ...n, pendingStatus: status }, n.pending.value, status)
    all {
      n.phase != detail::decided, n.hasPending, n.pendingStatus != 1, status != 0,
      verdictOK(n.pending.value, status),
      detail::nodes' = detail::nodes.set(p, updated),
      detail::signed' = detail::signed, detail::headers' = detail::headers,
    }
  }

  // Full original relation is literally retained. Extra structured and arbitrary
  // frame branches use only the new actions; no safety/correspondence filtering.
  action additionalStep = {
    nondet p = detail::correct.oneOf()
    nondet status = Set(0, 1, 2).oneOf()
    any {
      validate(p, status), validatePending(p, status),
      { nondet h = detail::headers.oneOf();
        nondet formA = Set(false, true).oneOf(); deliverHeader(p, h, formA, status) },
      { nondet h = detail::headers.oneOf(); receiveDecision(p, h, status) },
    }
  }
  action additionalFrame = {
    nondet p = detail::correct.filter(p => detail::nodes.get(p).phase != detail::decided).oneOf()
    nondet a = detail::signed.oneOf()
    nondet b = detail::signed.oneOf()
    nondet c = detail::signed.oneOf()
    nondet d = detail::signed.oneOf()
    nondet e = detail::signed.oneOf()
    nondet len = 0.to(detail::members.size() + 1).oneOf()
    nondet h = detail::headers.union(Set(detail::noHeader)).oneOf()
    nondet present = Set(false, true).oneOf()
    nondet formA = Set(false, true).oneOf()
    nondet status = Set(0, 1, 2).oneOf()
    all {
      assert(detail::members.size() <= 4),
      receive(p, List(a, b, c, d, e).slice(0, len), h, present, formA, status),
    }
  }
  action fullStep = any { detail::fullStep, additionalStep, additionalFrame }

  // Same transition monitor predicates as correspondence.qnt:13-76, applied
  // to this instance, including the new actions. These are assertions, not guards.
  var previousNodes: int -> detail::Node
  var previousSigned: Set[detail::Vote]
  pure def polkaIn(history: Set[detail::Vote], r: int, v: int): bool =
    detail::quorum(detail::tupleSigners(history, r, detail::prevote, v))
  pure def hasVote(history: Set[detail::Vote], p: int, r: int, k: int): bool =
    history.exists(v => v.signer == p and v.round == r and v.kind == k)
  pure def kernelAllowsPV(n: detail::Node, history: Set[detail::Vote], v: int): bool = or {
    v == detail::nil,
    n.lockRound == detail::absent,
    n.lockValue == v,
    detail::rounds.exists(vr => vr < n.round and n.lockRound <= vr and polkaIn(history, vr, v)),
  }
  val newCorrectVotes = detail::signed.exclude(previousSigned)
    .filter(v => detail::correct.contains(v.signer) and v.kind != 0)
  val prevotesRefine = newCorrectVotes.filter(v => v.kind == detail::prevote).forall(v => {
    val before = previousNodes.get(v.signer)
    and {
      v.round == before.round,
      not(hasVote(previousSigned, v.signer, v.round, detail::prevote)),
      kernelAllowsPV(before, previousSigned, v.value),
    }
  })
  val precommitsRefine = newCorrectVotes.filter(v => v.kind == detail::precommit).forall(v => {
    val before = previousNodes.get(v.signer)
    val after = detail::nodes.get(v.signer)
    and {
      v.round == before.round,
      hasVote(previousSigned, v.signer, v.round, detail::prevote),
      not(hasVote(previousSigned, v.signer, v.round, detail::precommit)),
      v.value == detail::nil or polkaIn(previousSigned, v.round, v.value),
      if (v.value == detail::nil) {
        after.lockRound == before.lockRound and after.lockValue == before.lockValue
      } else { after.lockRound == v.round and after.lockValue == v.value },
    }
  })
  val frameConditions = and {
    previousSigned.subseteq(detail::signed),
    newCorrectVotes.size() <= 1,
    detail::correct.forall(p => {
      val before = previousNodes.get(p)
      val after = detail::nodes.get(p)
      val newPC = newCorrectVotes.exists(v => v.signer == p and v.kind == detail::precommit and v.value != detail::nil)
      and {
        before.round <= after.round,
        (before.round < after.round) implies not(newCorrectVotes.exists(v => v.signer == p)),
        not(newPC) implies (after.lockRound == before.lockRound and after.lockValue == before.lockValue),
      }
    }),
  }
  val decisionsRefine = detail::correct.forall(p => {
    val before = previousNodes.get(p)
    val after = detail::nodes.get(p)
    (before.decision == detail::nil and after.decision != detail::nil) implies and {
      before.hasPending,
      before.pendingStatus == 1,
      after.decision == before.pending.value,
      detail::quorum(detail::tupleSigners(previousSigned, before.pending.round,
        detail::precommit, before.pending.value)),
    }
  })
  val correspondence = prevotesRefine and precommitsRefine and frameConditions and decisionsRefine
  val safety = detail::safety
  val checked = correspondence and safety
  val falseNegative = detail::correct.exists(p => {
    val n = detail::nodes.get(p)
    (n.hasSlot and n.status == 2 and detail::VALID.contains(n.slot.value)) or
      (n.hasPending and n.pendingStatus == 2 and detail::VALID.contains(n.pending.value))
  })
  val revalidatedSlot = detail::correct.exists(p => {
    val before = previousNodes.get(p)
    val after = detail::nodes.get(p)
    before.hasSlot and after.hasSlot and before.slot == after.slot and
      before.status == 2 and after.status == 1
  })
  val someDecision = detail::someDecision
  action capture = all { previousNodes' = detail::nodes, previousSigned' = detail::signed }
  action init = all {
    detail::init,
    previousNodes' = detail::correct.mapBy(_ => detail::initialNode),
    previousSigned' = detail::allFaultyVotes.union(detail::correct.map(p => detail::vote(p, 0, 0, detail::nil))),
  }
  action step = all { capture, fullStep }
  action check(ok: bool): bool = all { capture, assert(ok), detail::stutter }
  action header(p, h, formA, status) = all { capture, deliverHeader(p, h, formA, status) }
  action receiveDEC(p, h, status) = all { capture, receiveDecision(p, h, status) }
  action callback(p, status) = all { capture, validate(p, status) }
  action pendingCallback(p, status) = all { capture, validatePending(p, status) }
  action publish(p, v) = all { capture, detail::publish(p, v) }
  action pv(p, timeout) = all { capture, detail::castPV(p, timeout) }
  action nilPC(p) = all { capture, detail::nilPC(p) }
  action polka(p) = all { capture, detail::polka(p) }
  action cert(p, r, k, v) = all { capture, detail::deliverCertificate(p, r, k, v) }
  action decide(p) = all { capture, detail::decide(p) }
  action enterNext(p) = all { capture, detail::timeoutRound(p) }
  action pinRow(p) = all { capture, detail::pinRow(p) }
  action recover(p) = all { capture, detail::recover(p) }
  pure def makeHeader(r: int, v: int, vr: int): detail::Header = detail::header(r, v, vr)
  pure def saltedHeader(r: int, v: int, vr: int, salt: int): detail::Header =
    { ...detail::header(r, v, vr), salt: salt }
  pure val nil = detail::nil
  pure val prevote = detail::prevote
  pure val precommit = detail::precommit
  val nodes = detail::nodes
}
module permissiveEqual {
  import permissiveValidity(Weights = Map(0 -> 1, 1 -> 1, 2 -> 1, 3 -> 1),
    Faulty = Set(0), MaxRound = 3).*
}
module permissiveWeighted {
  import permissiveValidity(Weights = Map(0 -> 2, 1 -> 3, 2 -> 2, 3 -> 2),
    Faulty = Set(0), MaxRound = 3).*
}
