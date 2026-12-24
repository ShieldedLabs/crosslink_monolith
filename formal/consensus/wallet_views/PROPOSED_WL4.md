# Proposed WL4 comparison fixture (not the draft)

`ProposedWL4.tla` is a **separate, synthetic comparison** for candidate P-120 in `formal/properties.toml` and phase 5 of the plan. It does not edit `Wallet.tla`, `WalletReadiness.tla`, any draft ZIP, the registry, RPCs or node behavior. The existing draft requires the **final marker's** timestamp to be recent **on every report**. The proposed initial gate instead requires (1) the best chain to contain the release checkpoint, (2) fin to cover that checkpoint, (3) sync-service readiness and (4) a recent **PoW best tip**. Only after that gate succeeds is checkpoint-bound completion remembered across ordinary restart. Restores, corruption recovery, deletion and checkpoint change invalidate it; an explicit new opening must meet all initial conditions again. Once complete, verified finality can be reported despite a stale best tip or disconnected sync service, with accurate, separately visible tip-freshness and sync-readiness indicators. A sync flag alone is not evidence of safe voting or of certificate verification.

| Reachable bounded witness (`Recency = 1`) | Draft predicate | Proposed fixture |
|---|---|---|
| Fin reaches checkpoint `A` at time 0; sync is not ready. | Allows finality (fin timestamp fresh). | Initial gate closed. |
| Fin remains `A` with timestamp 0; a new best block `C` arrives at time 2 and sync is ready. | Blocks (fin timestamp stale). | Initial gate opens (tip timestamp 2). |
| Gate opened earlier; time 2 makes both timestamps stale and the sync service becomes unready. | Blocks finality. | Reports previously verified `A`, with `freshness = false` and `syncReady = false`. |
| Under the same stall and unavailable sync service, fin `B` is newly verified. | Blocks finality. | Can report verified `B` with both indicators false. |

`check_proposed_wl4.py` runs TLC with one worker and a **private Java temporary directory**, checks normal bounds `Recency = 0, 1, 2`, checks eight negative-invariant reachability witnesses against independently interpreted terminal TLC states, and detects eleven injected unsafe gates, reset failures, hidden indicators and an unverified marker. It also checks that forbidding stalled reports loses the continued-report witness **while a completed stalled state remains reachable**. This is existential reachability, not a fairness or liveness proof; it does not assert that a scheduler must actually issue a report. From the repo root, with TLC on `PATH`:

```
python3 -B formal/consensus/wallet_views/check_proposed_wl4.py
```

Every identity and timestamp in this fixture is invented. `VerifyNextFin` assumes independently verified, durable finality, and the chain only extends; `ServiceReady`/`ServiceUnready` are abstract sync-service observations, **not** a claim that connection alone makes syncing ready. Authenticity of PoW timestamps, sync-service behavior, reorg handling, storage durability, subscriptions and live wallet output remain untested. `Recency` is **only a parameter**: the three finite values are examples, not an agreed freshness threshold or stability window. This comparison is not a protocol or deployment decision.
