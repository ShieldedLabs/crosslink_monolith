// Seeded continuations replay a real tested prefix, not an assumed safe state.
module permissiveValidityContinuationCases {
  const ContinuationWeights: int -> int
  import permissiveValidityCases(TestWeights = ContinuationWeights).* from "./permissive_validity_tests"

  // This existing concrete run creates actual PV/PC certificates, locks nodes
  // 1 and 2, pins false-Invalid PEND at node 3, resolves a separate fresh copy,
  // and decides 1 at node 3. Every sample replays that full reachable prefix.
  run certifiedRandomContinuationTest = falseInvalidPendingThenSeparateValidCopyDecidesTest
    .then(certifiedPrefixCheck)
    // checkedContinuationStep is unchanged wrapper step followed by check:
    // the invariant is asserted AFTER every transition via a check stutter,
    // not used in step's enabling conditions or nondeterministic choice.
    .then(100.reps(_ => checkedContinuationStep))
}
module permissiveContinuationsEqual {
  import permissiveValidityContinuationCases(ContinuationWeights = Map(0 -> 1, 1 -> 1, 2 -> 1, 3 -> 1)).*
}
module permissiveContinuationsWeighted {
  import permissiveValidityContinuationCases(ContinuationWeights = Map(0 -> 2, 1 -> 3, 2 -> 2, 3 -> 2)).*
}
