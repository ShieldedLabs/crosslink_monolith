// Additional finite induction instances of the unchanged crash-cut transition
// system. Keep these separate so baseline module names and retained logs remain
// reproducible. Nil=0 plus two competing nonnil values in both instances.
module durability2 {
  import durability(MAX_H = 2, MAX_R = 2, NV = 2, SKIP_WRITE_BEFORE_SIGN = false,
                    ALLOW_ROLLBACK = false, SPLIT_LOCK_WRITE = false).* from "./durability"

  run threeRoundRecoveryTest =
    init.then(SetIntent(1, 1)).then(Checkpoint).then(Sign(1)).then(Crash)
      .then(NextRound).then(SetIntent(1, 0)).then(Checkpoint).then(Sign(1))
      .then(Crash).expect(vol.lr == 0 and vol.lv == 1)
      .then(NextRound).then(SetIntent(1, 2)).then(Checkpoint).then(Sign(1))
      .then(Checkpoint).then(Publish({ h: 0, r: 2, k: 1, v: 2 }))
      .then(Crash).expect(dur.lr == 2 and dur.lv == 2 and signed.size() == 3 and Inductive)
      .then(NextHeight).then(Checkpoint).then(Crash)
      .then(SetIntent(1, 2)).then(Checkpoint).then(Sign(1))
      .then(NextHeight).then(Checkpoint).then(Crash)
      .then(SetIntent(1, 1)).then(Checkpoint).then(Sign(1))
      .expect(dur.h == 2 and signed.size() == 5 and Inductive)

  // This deliberately broader safety model is NOT a direct lock-origin
  // refinement: it may retire a prepared PC intent before fencing that intent.
  // Concrete synchronous materialize() rules out this schedule; see audit.
  run preparedRetirementOverapproxTest =
    init.then(SetIntent(1, 1)).then(NextRound).then(Checkpoint)
      .expect(dur.lr == 0 and dur.lv == 1 and dur.intent.get(1) == -1
        and signed == Set() and Inductive)
}
