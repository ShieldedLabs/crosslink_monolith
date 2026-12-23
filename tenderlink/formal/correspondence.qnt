// Transition monitor for the EXISTING retained-evidence model, not a Rust proof.
// The monitored action is fullStep unmodified: no conformance guard filters it.
module correspondenceMonitor {
  const Weights: int -> int
  const Faulty: Set[int]
  const MaxRound: int
  import engine(WEIGHTS = Weights, FAULTY = Faulty, MAX_ROUND = MaxRound,
    VALUES = Set(1, 2), VALID = Set(1, 2)) as detail from "./engine"

  var previousNodes: int -> detail::Node
  var previousSigned: Set[detail::Vote]

  pure def polkaIn(history: Set[detail::Vote], r: int, v: int): bool =
    detail::quorum(detail::tupleSigners(history, r, detail::prevote, v))
  pure def hasVote(history: Set[detail::Vote], p: int, r: int, k: int): bool =
    history.exists(v => v.signer == p and v.round == r and v.kind == k)

  // kernel.qnt:57-67 with the node and authenticated history passed explicitly.
  // Header/slot/status are absent from this guard: the kernel is permissive.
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
  // Observe produced certificates, not the local round or certificate arrival order.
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
  val checked = correspondence and detail::safety

  action capture = all {
    previousNodes' = detail::nodes,
    previousSigned' = detail::signed,
  }
  action init = all {
    detail::init,
    previousNodes' = detail::correct.mapBy(_ => detail::initialNode),
    previousSigned' = detail::allFaultyVotes.union(detail::correct.map(p => detail::vote(p, 0, 0, detail::nil))),
  }
  action step = all { capture, detail::fullStep }
  action check(ok: bool): bool = all { capture, assert(ok), detail::stutter }
  action publish(p, v) = all { capture, detail::publish(p, v) }
  action header(p, h, formA, status) = all { capture, detail::deliverHeader(p, h, formA, status) }
  action pv(p, timeout) = all { capture, detail::castPV(p, timeout) }
  action nilPC(p) = all { capture, detail::nilPC(p) }
  action polka(p) = all { capture, detail::polka(p) }
  action cert(p, r, k, v) = all { capture, detail::deliverCertificate(p, r, k, v) }
  action receiveDEC(p, h, status) = all { capture, detail::receiveDecision(p, h, status) }
  action decide(p) = all { capture, detail::decide(p) }
  action enterNext(p) = all { capture, detail::timeoutRound(p) }
  action recover(p) = all { capture, detail::recover(p) }
  action validatePending(p, status) = all { capture, detail::validatePending(p, status) }
  pure def makeHeader(r: int, v: int, vr: int): detail::Header = detail::header(r, v, vr)
  pure val prevote = detail::prevote
  pure val precommit = detail::precommit
  pure val nil = detail::nil
  pure val initialNode = detail::initialNode
  pure val allFaultyVotes = detail::allFaultyVotes
  val nodes = detail::nodes
}

module correspondence {
  import correspondenceMonitor(Weights = Map(0 -> 1, 1 -> 1, 2 -> 1, 3 -> 1),
    Faulty = Set(3), MaxRound = 2).*

  run quorumReady = init.then(publish(0, 1))
    .then(header(1, makeHeader(0, 1, -1), false, 1))
    .then(header(2, makeHeader(0, 1, -1), false, 1))
    .then(pv(0, false)).then(check(checked))
    .then(pv(1, false)).then(check(checked))
    .then(pv(2, false)).then(check(checked))
  run decisionReady = quorumReady
    .then(cert(0, 0, prevote, 1)).then(polka(0)).then(check(checked))
    .then(cert(1, 0, prevote, 1)).then(polka(1)).then(check(checked))
    .then(cert(2, 0, prevote, 1)).then(polka(2)).then(check(checked))

  run decisionAndOldDECAfterRoundAndRecoveryTest = decisionReady
    .then(cert(2, 0, precommit, 1)).then(enterNext(2)).then(check(checked))
    .then(recover(2)).then(check(checked))
    .then(receiveDEC(2, makeHeader(0, 1, -1), 0)).then(check(checked))
    .then(validatePending(2, 1)).then(decide(2)).then(check(checked))
    .then(check(nodes.get(2).decision == 1 and nodes.get(2).round == 1))

  run nilPrecommitThenLateVCRefinesStutterTest = quorumReady
    .then(nilPC(0)).then(check(checked))
    .then(cert(0, 0, prevote, 1)).then(polka(0)).then(check(checked))
    .then(check(nodes.get(0).lockRound == -1 and nodes.get(0).validRound == 0))

  run nilRetainsLockTest = decisionReady
    .then(cert(0, 0, precommit, 1)).then(enterNext(0)).then(check(checked))
    .then(pv(0, true)).then(check(checked)).then(nilPC(0)).then(check(checked))
    .then(check(nodes.get(0).lockValue == 1 and nodes.get(0).lockRound == 0))

  // Negative control at the abstraction boundary: no fabricated Rust input.
  // Forgetting provenance would incorrectly allow a conflicting nonnil PV.
  run missingJustificationIsDetectedTest = init.then(check({
    val locked = { ...initialNode, round: 2, lockRound: 0, lockValue: 1 }
    not(kernelAllowsPV(locked, allFaultyVotes, 2)) and
      kernelAllowsPV(locked, allFaultyVotes, nil)
  }))
}

module correspondenceWeighted {
  import correspondenceMonitor(Weights = Map(0 -> 3, 1 -> 3, 2 -> 1, 3 -> 1),
    Faulty = Set(2, 3), MaxRound = 2).*
}
