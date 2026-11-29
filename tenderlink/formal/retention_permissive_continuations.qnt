// Each sample replays an actual reachable prefix before 100 random steps.
module retention_permissive_continuations {
  import retention_permissive_tests.* from "./retention_permissive_tests"

  run publishedDecisionContinuationTest = freshValidRepairsPendingAndPublishesTest
    .then(decisionPrefixCheck)
    .then(100.reps(_ => checkedContinuationStep))

  run falseInvalidCallbackContinuationTest = falseInvalidCallbackAdmittedTest
    .then(negativePrefixCheck)
    .then(100.reps(_ => checkedContinuationStep))
}
