// Unbounded INTEGER quorum arithmetic, not finite-roster enumeration.
// Eight nonnegative masses partition voters by membership in A, B and Faulty.
// h10 = honest and in A only; b11 = faulty and in both, etc.
// No quorum-intersection property is assumed by init or step.
module weighted_arithmetic {
  var h00: int
  var h10: int
  var h01: int
  var h11: int
  var b00: int
  var b10: int
  var b01: int
  var b11: int

  val honest = h00 + h10 + h01 + h11
  val faulty = b00 + b10 + b01 + b11
  val total = honest + faulty
  val a = h10 + h11 + b10 + b11
  val b = h01 + h11 + b01 + b11
  val honestA = h10 + h11
  val intersection = h11 + b11
  def quorum(w: int): bool = 3 * w > 2 * total
  def witness(w: int): bool = 3 * w > total

  // Non-strict fault bound suffices for these safety/intersection claims.
  val safetyFaultBound = 3 * faulty <= total
  val wa1 = (safetyFaultBound and quorum(a) and quorum(b)).implies(h11 > 0)
  val wa2 = (safetyFaultBound and quorum(a)).implies(witness(honestA))
  val wa3 = (safetyFaultBound and witness(a)).implies(honestA > 0)
  // A quorum of correct validators alone requires the STRICT operating bound.
  val wa4 = (3 * faulty < total).implies(quorum(honest))
  val wa5 = (quorum(a) and witness(b)).implies(intersection > 0)

  // Exact scalar bound for integral quorum masses. Actual roster subset sums
  // can make the sufficient bound stronger still; this does not promise liveness.
  val minimumQuorum = (2 * total) / 3 + 1
  val integralFaultBound = faulty < 2 * minimumQuorum - total
  val integralIntersection =
    (integralFaultBound and quorum(a) and quorum(b)).implies(h11 > 0)
  val arithmeticSafety = wa1 and wa2 and wa3 and wa4 and wa5 and integralIntersection

  // These assertions are INTENTIONALLY FALSE. Separate SMT runs must find a
  // counterexample to each: missing fault premise, safety versus availability,
  // and evidence that the arithmetic domain is not truncated to machine ints.
  val withoutFaultControl = (quorum(a) and quorum(b)).implies(h11 > 0)
  val strictAvailabilityControl =
    (total > 0 and safetyFaultBound).implies(quorum(honest))
  val unboundedDomainControl = total < 1000000000000000000000000000000

  action masses(x00: int, x10: int, x01: int, x11: int,
                y00: int, y10: int, y01: int, y11: int): bool = all {
    h00' = x00, h10' = x10, h01' = x01, h11' = x11,
    b00' = y00, b10' = y10, b01' = y01, b11' = y11,
  }

  action init = {
    nondet x00 = Nat.oneOf()
    nondet x10 = Nat.oneOf()
    nondet x01 = Nat.oneOf()
    nondet x11 = Nat.oneOf()
    nondet y00 = Nat.oneOf()
    nondet y10 = Nat.oneOf()
    nondet y01 = Nat.oneOf()
    nondet y11 = Nat.oneOf()
    masses(x00, x10, x01, x11, y00, y10, y01, y11)
  }
  action step = masses(h00, h10, h01, h11, b00, b10, b01, b11)

  run oneThirdSafetyButNotAvailabilityTest = masses(0, 0, 0, 2, 0, 0, 0, 1)
    .then(all {
      assert(total == 3 and 3 * faulty == total),
      assert(quorum(a) and quorum(b) and h11 > 0),
      assert(not(quorum(honest)) and arithmeticSafety), step,
    })

  run integralGranularitySafetyTest = masses(0, 1, 1, 1, 0, 0, 0, 2)
    .then(all {
      assert(total == 5 and faulty == 2 and minimumQuorum == 4),
      assert(not(safetyFaultBound) and integralFaultBound),
      assert(quorum(a) and quorum(b) and h11 > 0 and arithmeticSafety), step,
    })

  // Negative control: the arithmetic detects disjoint honest quorum portions
  // once the sufficient bound is removed. This is an abstract mass example.
  run absentFaultBoundControlTest = masses(0, 1, 1, 0, 0, 0, 0, 2)
    .then(all {
      assert(quorum(a) and quorum(b) and h11 == 0),
      assert(not(safetyFaultBound) and not(integralFaultBound)),
      assert(arithmeticSafety), step,
    })
}
