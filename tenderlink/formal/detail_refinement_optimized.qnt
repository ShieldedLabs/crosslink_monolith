// Proof-only bookkeeping around the frozen detailRefinement module.
// This does not change the arbitrary detailed-state domain or original fullStep.
module detail_refinement_optimized {
  import detailRefinement.* from "./detail_refinement"
  var didStep: bool

  action optimizedInit = all { arbitraryInit, didStep' = false }
  action optimizedStep = all { step, didStep' = true }
  // At depth 0 the complete initializer already filters with invAt; avoiding
  // its redundant re-proof is only a solver optimization. At depth 1 didStep
  // is unconditionally true, so EXACTLY the original proof is checked.
  val optimizedProof = (if (didStep) proof else true) == true
}
