// Two-height configuration/parent composition boundary, not a tenderlink refinement.
// One certificate round per context: fixed-height cross-round locking belongs
// to kernel.qnt. Quorum agreement is ASSERTED below, never an action guard.
module compositionBase {
  const TrustedAdoption: bool
  const SoundValidity: bool
  val Contexts = Set(0, 1, 2)
  val Nodes = Set(0, 1, 2, 3)
  val Correct = Set(0, 1)
  val Faulty = Set(2, 3)
  val Weights = Map(0 -> 3, 1 -> 3, 2 -> 1, 3 -> 1)
  val Total = 8
  // Context 0 is genesis-authorized height 0. Contexts 1 and 2 are
  // alternative height-1 rosters authorized by height-0 values 1 and 2.
  // Physical keys are (context, node): ALL adjacent rosters are disjoint.
  def height(c: int): int = if (c == 0) 0 else 1
  def values(c: int): Set[int] = if (c == 0) Set(1, 2) else Set(3, 4)
  def parent(v: int): int = if (v == 3) 1 else if (v == 4) 2 else 0
  val AllVotes = Contexts.fold(Set(), (acc, c) =>
    acc.union(tuples(Set(c), Nodes, values(c))))
  val FaultyVotes = AllVotes.filter(t => Faulty.contains(t._2))
  var adopted: Set[int]
  // Authenticated ghost evidence, not storage allocated to the implementation.
  var signed: Set[(int, int, int)]
  def signers(c: int, v: int): Set[int] =
    Nodes.filter(n => signed.contains((c, n, v)))
  def certificate(c: int, v: int): bool =
    3 * signers(c, v).fold(0, (w, n) => w + Weights.get(n)) > 2 * Total
  def voted(c: int, n: int): bool =
    values(c).exists(v => signed.contains((c, n, v)))

  action init = all { adopted' = Set(0), signed' = FaultyVotes }
  action adopt(c: int): bool = all {
    Set(1, 2).contains(c), not(adopted.contains(c)),
    not(TrustedAdoption) or certificate(0, c),
    adopted' = adopted.union(Set(c)), signed' = signed,
  }
  action sign(c: int, n: int, v: int): bool = all {
    adopted.contains(c), Correct.contains(n), values(c).contains(v),
    not(voted(c, n)),
    not(SoundValidity) or c == 0 or parent(v) == c,
    signed' = signed.union(Set((c, n, v))), adopted' = adopted,
  }
  action stutter = all { adopted' = adopted, signed' = signed }
  action check(p: bool): bool = all { assert(p), stutter }
  action step = any {
    nondet c = Set(1, 2).oneOf()
    adopt(c),
    nondet c = Contexts.oneOf()
    nondet n = Correct.oneOf()
    nondet v = values(c).oneOf()
    sign(c, n, v),
    stutter,
  }
  val typed = and {
    adopted.in(Contexts.powerset()), adopted.contains(0),
    signed.in(AllVotes.powerset()), FaultyVotes.subseteq(signed),
    Contexts.forall(c => Correct.forall(n => and {
      values(c).filter(v => signed.contains((c, n, v))).size() <= 1,
      voted(c, n) implies adopted.contains(c),
    })),
  }
  val localAgreement = Contexts.forall(c => values(c).forall(v =>
    values(c).forall(u => (certificate(c, v) and certificate(c, u)) implies v == u)))
  val agreement = Contexts.forall(c => Contexts.forall(d =>
    values(c).forall(v => values(d).forall(u =>
      (height(c) == height(d) and certificate(c, v) and certificate(d, u)) implies v == u))))
  val authorized = adopted.forall(c => c == 0 or certificate(0, c))
  val integrity = Contexts.forall(c => values(c).forall(v =>
    certificate(c, v) implies (c == 0 or certificate(0, c))))
  val validity = Contexts.forall(c => values(c).forall(v =>
    certificate(c, v) implies (c == 0 or (parent(v) == c and certificate(0, parent(v))))))
  val safety = typed and localAgreement and agreement and authorized and integrity and validity
  // Validity is deliberately absent: no external-validity premise is needed
  // for agreement once a unique authorized context is obtained.
  val agreementOnly = typed and localAgreement and agreement and authorized and integrity
}

module composition {
  import compositionBase(TrustedAdoption = true, SoundValidity = true).*
  run disjointRosterCompositionTest = init
    .then(sign(0, 0, 1)).then(sign(0, 1, 1)).then(adopt(1))
    .then(sign(1, 0, 3)).then(sign(1, 1, 3))
    .then(check(certificate(1, 3) and safety))
  run eitherParentReachableTest = init
    .then(sign(0, 0, 2)).then(sign(0, 1, 2)).then(adopt(2))
    .then(sign(2, 0, 4)).then(sign(2, 1, 4))
    .then(check(certificate(2, 4) and safety))
}

module compositionUntrusted {
  import compositionBase(TrustedAdoption = false, SoundValidity = true).*
  // Both height-1 rosters meet the strict <1/3 fault premise. Each has
  // agreement internally; neither has authority from an agreed height-0 prefix.
  run unauthorizedForkDetectedTest = init.then(adopt(1)).then(adopt(2))
    .then(sign(1, 0, 3)).then(sign(1, 1, 3))
    .then(sign(2, 0, 4)).then(sign(2, 1, 4))
    .then(check(localAgreement and not(agreement)))
}

module compositionUnsound {
  import compositionBase(TrustedAdoption = true, SoundValidity = false).*
  run invalidDecisionWithoutDisagreementTest = init
    .then(sign(0, 0, 1)).then(sign(0, 1, 1)).then(adopt(1))
    .then(sign(1, 0, 4)).then(sign(1, 1, 4))
    .then(check(agreementOnly and not(validity)))
}

module compositionWeights {
  // Pure arithmetic control: SAME keys and namespace but different weights.
  // A static compromised set {2,3} has 2/7 weight in EACH candidate config.
  // Correct key 0 signs only value 1; correct key 1 signs only value 2.
  // Both contexts nevertheless have a conflicting quorum. Signing config hashes
  // would prevent reinterpretation, but NOT two separately authorized instances.
  val A = Map(0 -> 4, 1 -> 1, 2 -> 1, 3 -> 1)
  val B = Map(0 -> 1, 1 -> 4, 2 -> 1, 3 -> 1)
  def w(m: int -> int, s: Set[int]): int = s.fold(0, (acc, n) => acc + m.get(n))
  pure val badWeights = and {
    3 * w(A, Set(2, 3)) < 7,
    3 * w(B, Set(2, 3)) < 7,
    3 * w(A, Set(0, 2, 3)) > 14,
    3 * w(B, Set(1, 2, 3)) > 14,
  }
  run sameKeysDifferentWeightsTest = assert(badWeights)
}
