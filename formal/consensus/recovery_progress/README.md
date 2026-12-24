# Conditional P-088/089/090 recovery checks

Run from the repository root with TLC 2.19 on `PATH`:

```sh
python3 -B formal/consensus/recovery_progress/check.py
python3 -B formal/consensus/moving_target/check_moving_target.py
python3 -B formal/consensus/rotation/check.py
```

`RecoveryProgress` fixes the decided target at two slots. `verified` is an
ordered, checked prefix: a valid body must match its commitment, and an
identity-bound decision needs its exact certificate. The model distinguishes
missing from invalid material, permits a single interruption and restart only
with matching continuity, and requires the restored roster, locks, private
signing state and no halt before voting. Those inputs are premises, not proofs
that any import or runtime provides them. Four one-slot readiness fixtures
individually withhold the correct roster, restored locks, available private
signing history or absence of an applicable halt. Each checks `NoUnsafeVote`
**and** temporal reachability of `verified = Target /\ ~Ready /\ ~voted` on
fair executions, so public verification genuinely completes without granting
permission to vote. Paired test-only `OmitReadyGate` controls change just the
named guard; TLC traces reach an exact-certificate, valid-body public prefix
and then detect an unauthorized vote. These fixtures disable historical
handover to isolate readiness and keep exploration small. They do not establish
that roster, locks, private history or halt state are correctly recovered by
an implementation, nor decide when a halt applies.

## Interrupted import and assumed continuity

`InterruptedImport` is a two-slot, test-only specialization of the same
recovery actions. It permits interruption only after slot 1 has been checked
and the valid body **and exact certificate** for slot 2 are pending but not
yet verified. Interruption preserves the checked prefix, drops the pending
successor and clears private readiness. An intentionally false invariant
produces a trace from the pending state to the stopped state; a second
reachability witness shows the stopped state entering `diverged` when the
assumed continuity check does not match. The divergent fixture also checks
that this state is reached on fair runs and, from then on, **every subsequent
state** retains the prefix and has not voted. This tests verification and vote
transitions, not just the definition of `Ready`.

With the *same* prefix, evidence, service and readiness premises but matching
continuity, a fair restart can reacquire the dropped successor, check its
exact certificate, restore private readiness and vote; a witness trace checks
that actual sequence. Two counterfactual controls change only the test-only
`BypassDivergence` switch, reactivating an already divergent import. They
exhibit subsequent verification and voting using the ordinary recovery
actions. The intentionally false witness invariants are reachability probes,
not safety failures. The fixture restricts verification of slot 2 until after
interruption and disables historical handover to isolate this comparison.
Whether continuity matches is **supplied**, not proved to be accurately
checked, persisted or revalidated by production; no restart policy is set.

A live source serves slots `1..LiveEnd`. Its retirement requires `historyOn`
and **checked historical coverage of every slot in `1..LiveEnd`**, even when
this receiver already verified some of them. `CheckHistorical(i)` assumes
historical storage independently checked both committed body bytes and the
required evidence; it does not derive this from the receiving node's progress.
`LaterRecovery` starts a separate receiver at slot zero after retirement and
checks that fair historical service lets it recover the entire retired range.
The suffix-only handover control first consumes slot 1 from the live source,
then retires with historical coverage of slot 2 but not slot 1. An independent
receiver would be stranded on slot 1. Historical storage permanence and fair
reachable delivery are assumed, not established by this model.

## Conditional composition boundary

- `Service` is the **guaranteed number of correctly checked recoveries per
  epoch**, including byte availability, admission, processing, verification
  and durable storage. It is not a production throughput measurement.
  `FixedService` (`Service > 0`) uses only the positivity of that premise
  for finite fixed-target progress under per-slot weak fairness; this model
  does not account for how many steps occur within an epoch. The `NoService`
  temporal control stalls a fair run.
- A moving tip additionally needs `MovingCapacity` (`Service > MaxArrival`),
  with the **same epoch and service units** as
  [`MovingTarget`](../moving_target/MovingTarget.tla). The positive fixture
  uses `(Service, MaxArrival) = (2, 1)`, as in its moving-tip check. The
  moving-tip rate recurrence is checked separately, not refined by the
  individual recovery steps. Its `AvailableEpochs` assumes every needed
  body and its evidence can be checked during that epoch: the checked
  historical handover is one necessary source premise, but does not establish
  service at the required rate. Outage and late-restoration controls expose
  the dependence on availability even when `Service > MaxArrival`. A fixed
  target also passes at `(1, 1)`, while the moving-tip equal-rate control
  fails to drain. No such capacity bound has been measured in production.
- `RotationOverlap` presumes a fixed ordered roster, a start residue that
  already includes height, an honest proposer seat, an independently
  available proposer seat and a sufficiently long overlapping round window.
  The positive two-seat fixture has `RotationStart = 0`,
  `HonestSeats = AvailableSeats = {2}` and `OverlapRounds = {0, 1}`. The separate [`Rotation`](../rotation/Rotation.tla)
  lemma checks that *each* seat appears over a complete fixed-roster window;
  it does **not** supply overlap, honesty, service or timely validation. The
  `NoOverlap` and `NoProposer` fair temporal controls complete recovery but
  never vote: one has no overlapping honest turn, while the other has a
  complete rotation window but no reachable honest proposer.

These are bounded, synthetic assume-guarantee checks, not a theorem composing
network service, rotation and runtime recovery, a measured production rate or
a guarantee of decision termination. The checks do not model variable arrival
bursts, service queues, bounded elapsed time, forks, certificate assembly
across peers, real storage provenance or validation deadlines. Selection of
retention and timing policies remains for human review.
