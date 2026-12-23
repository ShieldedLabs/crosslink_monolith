// Fixed-instance encoding checks against the ORIGINAL imported pure definitions.
// These are not arbitrary-initializer/fullStep preservation proofs.
module detail_refinement_encoding_tests {
  import detailRefinement.* from "./detail_refinement"
  // Pure constructors/types only; the test trace uses detailRefinement's init.
  import engine(WEIGHTS = Map(0 -> 3, 1 -> 3, 2 -> 1, 3 -> 1), FAULTY = Set(2, 3),
    MAX_ROUND = 1, VALUES = Set(1, 2), VALID = Set(1, 2)) as d from "./engine"

  pure def membershipCert(ss: Set[d::Vote], r: int, k: int, v: int): bool =
    3 * ((if (ss.contains(d::vote(0, r, k, v))) 3 else 0) +
         (if (ss.contains(d::vote(1, r, k, v))) 3 else 0) +
         (if (ss.contains(d::vote(2, r, k, v))) 1 else 0) +
         (if (ss.contains(d::vote(3, r, k, v))) 1 else 0)) > 16

  // Exhaust the four relevant membership bits. The empty/full unrelated
  // records are sensitivity controls, not an enumeration of all 2^56 histories.
  val certificateEncodingCases = rounds.forall(r => Set(1, 2).forall(k => values.forall(v => {
    val matching = members.map(p => d::vote(p, r, k, v))
    matching.powerset().forall(s => Set(Set(), voteUniverse.exclude(matching)).forall(junk => {
      val ss = s.union(junk)
      cert(ss, r, k, v) == membershipCert(ss, r, k, v)
    }))
  })))
  run certificateEncodingTest = init.then(check(certificateEncodingCases))

  // The two ENTRY choices factor elementwise across the two correct owners.
  val entryEncodingCases = voteUniverse.forall(v => Set(false, true).forall(a =>
    Set(false, true).forall(b => {
      val e0 = if (a) Set(v) else Set()
      val e1 = if (b) Set(v) else Set()
      val pairs = e0.map(x => (0, x)).union(e1.map(x => (1, x)))
      pairs.filter(x => x._1 == 0).map(x => x._2) == e0 and
        pairs.filter(x => x._1 == 1).map(x => x._2) == e1
    })))
  run entryEncodingTest = init.then(check(entryEncodingCases))

  run pointwiseSignOnceTest = init.then(check(correct.forall(p => rounds.forall(r =>
    Set(1, 2).forall(k => values.map(v => d::vote(p, r, k, v)).powerset().forall(ss => {
      val old = ss.filter(x => x.signer == p and x.round == r and x.kind == k).map(x => x.value).size() <= 1
      val newer = values.forall(v => values.forall(w =>
        (ss.contains(d::vote(p, r, k, v)) and ss.contains(d::vote(p, r, k, w))) implies v == w))
      old == newer
    }))))))

  run pointwiseProjectionTest = init.then(check({
    val ns = correct.mapBy(_ => d::initialNode)
    voteUniverse.map(x => Set(x)).union(Set(Set(), voteUniverse)).forall(ss => {
      val old = project(ns, ss)
      old.pv == tuples(members, rounds, values).filter(t => ss.contains(d::vote(t._1, t._2, 1, t._3))) and
        old.pc == tuples(members, rounds, values).filter(t => ss.contains(d::vote(t._1, t._2, 2, t._3)))
    })
  }))

  run constructorDomainTest = init.then(check(and {
    correct == Set(0, 1), members == Set(0, 1, 2, 3), rounds == Set(0, 1),
    voteUniverse.size() == 56, d::allFaultyVotes.size() == 28,
    headerUniverse.size() == 12, slotUniverse.size() == 13,
    d::allFaultyHeaders == Set(),
    d::allFaultyVotes.subseteq(voteUniverse),
  }))

  run twoValueQuorumControlTest = init.then(check(Set(1, 2).forall(v => {
    val sufficient = Set(d::vote(0, 0, 1, v), d::vote(1, 0, 1, v))
    val insufficient = Set(d::vote(0, 0, 1, v), d::vote(2, 0, 1, v), d::vote(3, 0, 1, v))
    cert(sufficient, 0, 1, v) and membershipCert(sufficient, 0, 1, v) and
      not(cert(insufficient, 0, 1, v)) and not(membershipCert(insufficient, 0, 1, v))
  })))
}
