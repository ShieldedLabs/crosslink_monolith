// Pure relation sensitivity controls; NOT reachable detailed-state executions.
// The four actual detailed reachability controls remain in detail_refinement.qnt.
module detail_refinement_tests {
  import detailRefinement.* from "./detail_refinement"

  pure val empty: KernelImage = {
    pv: tuples(Set(2, 3), rounds, values), pc: tuples(Set(2, 3), rounds, values),
    round: correct.mapBy(_ => 0), lockRound: correct.mapBy(_ => -1), lockId: correct.mapBy(_ => 0),
  }
  pure val locked: KernelImage = {
    ...empty, round: empty.round.set(0, 1),
    lockRound: empty.lockRound.set(0, 0), lockId: empty.lockId.set(0, 1),
    pv: empty.pv.union(Set((0, 0, 1))), pc: empty.pc.union(Set((0, 0, 1))),
  }
  run secondPVRejectedTest = init.then(check(not(kernelNext(empty, {
    ...empty, pv: empty.pv.union(Set((0, 0, 1), (0, 0, 2))),
  }))))
  run pcWithoutPVRejectedTest = init.then(check(not(kernelNext(empty, {
    ...empty, pc: empty.pc.union(Set((0, 0, 0))),
  }))))
  run nonnilPCWithoutPolkaRejectedTest = init.then(check({
    val a = { ...empty, pv: empty.pv.union(Set((0, 0, 1))) }
    not(kernelNext(a, { ...a, pc: a.pc.union(Set((0, 0, 1))),
      lockRound: a.lockRound.set(0, 0), lockId: a.lockId.set(0, 1) }))
  }))
  run lockedConflictWithoutOlderPolkaRejectedTest = init.then(check(not(kernelNext(locked, {
    ...locked, pv: locked.pv.union(Set((0, 1, 2))),
  }))))
  run fiveOfEightWeightIsNotAQuorumTest = init.then(check({
    val a = { ...locked, pv: locked.pv.union(Set((1, 1, 2))) }
    not(kernelPolka(a, 1, 2)) and
      not(kernelNext(a, { ...a, pv: a.pv.union(Set((0, 1, 2))) }))
  }))
  run nilPCMustRetainLockTest = init.then(check({
    val a = { ...locked, pv: locked.pv.union(Set((0, 1, 0))) }
    val b = { ...a, pc: a.pc.union(Set((0, 1, 0))) }
    kernelNext(a, b) and not(kernelNext(a, {
      ...b, lockRound: b.lockRound.set(0, -1), lockId: b.lockId.set(0, 0),
    }))
  }))
  run simultaneousRoundAndPVRejectedTest = init.then(check(not(kernelNext(empty, {
    ...empty, pv: empty.pv.union(Set((0, 0, 1))), round: empty.round.set(1, 1),
  }))))
  run roundRegressionRejectedTest = init.then(check(not(kernelNext(locked, {
    ...locked, round: locked.round.set(0, 0),
  }))))
}
