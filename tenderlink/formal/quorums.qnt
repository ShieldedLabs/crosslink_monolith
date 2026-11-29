// Finite arithmetic cross-check of WA1--WA5; see README for the general proof.
// Not 3f+1 head counts: arbitrary positive weights 1..3 on four actual keys.
module quorums {
  pure val members = Set(0, 1, 2, 3)
  var weights: int -> int
  var faulty: Set[int]
  var a: Set[int]
  var b: Set[int]
  def w(ss: Set[int]): int = ss.fold(0, (sum, p) => sum + weights.get(p))
  val total = w(members)
  val correct = members.exclude(faulty)
  def q(ss: Set[int]): bool = 3 * w(ss) > 2 * total
  def witness(ss: Set[int]): bool = 3 * w(ss) > total
  val belowFaultBound = 3 * w(faulty) < total
  val wa1 = not(q(a) and q(b)) or a.intersect(b).intersect(correct).size() > 0
  val wa2 = not(q(a)) or witness(a.intersect(correct))
  val wa3 = not(witness(a)) or a.intersect(correct).size() > 0
  val wa4 = q(correct)
  val wa5 = not(q(a) and witness(b)) or a.intersect(b).size() > 0
  val weightedIntersection = not(belowFaultBound) or (wa1 and wa2 and wa3 and wa4 and wa5)
  action init = {
    nondet w0 = 1.to(3).oneOf()
    nondet w1 = 1.to(3).oneOf()
    nondet w2 = 1.to(3).oneOf()
    nondet w3 = 1.to(3).oneOf()
    nondet f = members.powerset().oneOf()
    nondet x = members.powerset().oneOf()
    nondet y = members.powerset().oneOf()
    all { weights' = Map(0 -> w0, 1 -> w1, 2 -> w2, 3 -> w3), faulty' = f, a' = x, b' = y }
  }
  action step = all { weights' = weights, faulty' = faulty, a' = a, b' = b }
  // Boundary checks for the implementation's STRICT predicates. An inclusive
  // threshold is a different rule, not automatically an agreement violation
  // under this strict Byzantine bound. These tests distinguish the rules.
  run strictThresholdTest = all {
    weights' = Map(0 -> 3, 1 -> 2, 2 -> 2, 3 -> 2), faulty' = Set(3),
    a' = Set(0), b' = Set(1, 2, 3),
  }.then(all {
    assert(not(witness(a)) and not(q(b)) and belowFaultBound and weightedIntersection), step
  })
  run inclusiveThresholdDistinguishedTest = all {
    weights' = Map(0 -> 1, 1 -> 1, 2 -> 1, 3 -> 3), faulty' = Set(0),
    a' = Set(0, 3), b' = Set(1, 2, 3),
  }.then(all {
    assert(belowFaultBound and 3 * w(a) == 2 * total and not(q(a))), step
  })
}
