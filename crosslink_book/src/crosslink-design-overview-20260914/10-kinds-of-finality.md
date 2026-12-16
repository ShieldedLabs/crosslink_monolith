<a id="section-10"></a>

## 10. KINDS OF FINALITY AND WHICH LEDGER STATE IS CURRENT

A node tracks four quantities:

| quantity | definition | kind |
|---|---|---|
| `best` | the chain sticky fork choice selects (section 9) | node-local fork-choice result |
| `candidate(H)` | `lca(snapshot(LF(H)), prune_σ(H))` | objective function of a block and its ancestry |
| `fin` | updated from `candidate(best)` by the rule of section 9 | node-local, monotone |
| `bft_final_snapshot` | `snapshot(B)` for the newest decided TFC `B` in the node's view | objective |

After each update:

```text
candidate(best) ⪯ fin ⪯ best
fin ⪯ bft_final_snapshot          (under Linearity and the BFT protocol's Final Agreement)
```

`fin` equals `candidate(best)` except after a reorganization that moved the candidate back.

### BFT finality (`bft_final_snapshot`)

The snapshot of the newest decided TFC. It is objective, and possibly on a chain the node does not consider best, for any length of time: it is on a chain the node switches to only when that chain has more work (section 9). A node's `fin` reaches it only through the node's own best chain.

<details>
<summary><strong>Other details</strong>: usage in conversation</summary>

"Crosslink finalized" in conversation usually means this.

</details>

### Local finality (`fin` / `local_finalized_tip`)

The node will not reorg past this block. It is node-local and monotone, advanced only from `candidate(best)` as in section 9. It always lies on the best chain and is at or below `bft_final_snapshot` (under Linearity).

<details>
<summary><strong>Implementation detail</strong>: persistence of <code>fin</code>, and the database finalized tip</summary>

`fin` is persisted in the finalized database as its own hash.

**Database finalized tip.** Not finality. It is the higher of `fin` and Zebra's reorg-depth commit, so it can be above `fin`. It is a physical commit boundary, not a cache of `fin`. Never report it as Crosslink finality. Finality readers take `fin`.

</details>

No protocol quantity lies between the best tip and `fin`. A "confirmed" display is plain PoW confirmation depth, never final.

### No bounded availability

Nothing in the protocol bounds how far the best chain can run ahead of finality. The *finality gap* is the number of blocks of the best chain above `fin`. A design could bound it in three parts: a limit `L` on the gap; a rule that admits a PoW block more than `L` blocks past its snapshot only if it is a stalled block, one that carries no ordinary spending (for Zcash, a coinbase-only block); and a client view that stays at most `L` blocks ahead of `fin` and never leaves its prefix. This design has none of them. The consequences:

- **`candidate(best)` can lag without any validity cost.** Extension permits `LF(H) = LF(parent(H))`, and Valid Context and Last Final Snapshot are always satisfiable by reusing the parent's `context_bft`, so a chain that never updates its context stays valid at any height. Progress of `fin` while the BFT protocol is live depends on miners following the context-selection procedure (section 4), which is not a validity rule. A miner with enough hash rate to dominate the best chain can withhold finality progress at no cost in validity.
- **The finality gap is unbounded.** During a finalization stall the best chain keeps accepting ordinary spending transactions at any distance past `fin`, and their rollback exposure grows with the gap. Nothing in consensus bounds the gap or restricts which transactions a block far past the snapshot may carry.
- **No client view is both available and guaranteed to extend `fin`.** An application that does not want to stop with finality reads the best tip or a confirmation prefix (Client views, below).
- **The application choice is between two views.** An application reads `fin` and stops with finality, or reads a best-chain view that never stops and has no bound on how much can be rolled back to `fin`.

Sticky fork choice keeps `fin ⪯ best`, which is the prefix relation a bounded client view would hold by definition. It does not limit the finality gap, and it costs local liveness whenever the dominant chain excludes `fin` (section 9).

<details>
<summary><strong>Rationale</strong>: why none of the three parts of a bound is kept</summary>

1. **The gap limit and the stalled-block rule.** The rule needs a definition of which blocks are stalled blocks, and a producer is constrained to produce them only while its own view of the finalization point is not advancing, so an adversary that subverts the BFT protocol without stopping finalization is never constrained. With no stalled blocks the rule would reduce to `height(H) − height(snapshot(LF(H))) ≤ L`. During a BFT stall no context can lower that depth, so the PoW chain would halt `L` blocks past the snapshot. That is bounded availability in its strictest form, and it is rejected: stopping the chain is a naive approach with serious security problems under proof of work, and any loss of best-chain liveness is a bug because it allows tail-thrashing attacks on the unfinalized tail. `L` and a stalled-block predicate have no other use.
2. **The bounded client view.** Such a view, `prune_μ(best)` when `fin ⪯ prune_μ(best)` and `fin` otherwise, differs from a plain confirmation depth only in its fallback to `fin`, which exists to keep `fin` below the view. Without a bound there is nothing for the view to bound.

The gap bound is technically independent of the rest of the construction: without it the protocol keeps its advantages, but the incentive to pull the finalization point forward is weaker. Under bounded availability a miner withholding finality progress would have been confined to stalled blocks after `L`. This design accepts the unbounded gap, and the withholding it allows, in exchange for never halting the chain.

</details>

### Client views

The best tip and a confirmation prefix `prune_k(best)` are proof-of-work views, not Crosslink quantities, and their security is proof of work's own Prefix Consistency:

```text
prune_σ(best_i^t) ⪯ best_j^u    for honest observations at t ≤ u
```

Prefix Consistency is a property assumed of qualifying executions of the PoW protocol (section 4, Assumptions and goals). It is not a Crosslink rule, and `fin` does not enforce it: if a later best chain displaces an earlier `σ`-confirmed prefix, an argument that assumes it no longer applies to that execution.

A prefix `prune_k(best)` can be an ancestor of `fin` even when every assumption holds; the reason is difficulty adjustment. After a reorganization the new branch can have a higher difficulty than the old one, so it can outweigh the old chain in fewer than `σ` blocks from the fork point, and its `σ`-deep prefix then need not descend from `fin`. It can conflict with `fin` only if Prefix Consistency at `σ` has failed: `fin ⪯ prune_σ(best^r)` for some earlier `r`, so Prefix Consistency gives `fin ⪯ best`, and every prefix of `best` is then comparable with `fin`.

A node withholds `fin` from clients until it is synced. Each release names a checkpoint: a block of the PoW chain. The node is synced once its best chain contains that block, `fin` is at or above it, and the time in the header of `fin` is recent. Until then it reports confirmation only. This is a sync-safety rule for what the node tells clients, not a validity or consensus rule, and it covers `fin` only.

### What clients see

| client view | value | meaning |
|---|---|---|
| best tip | `best` | the current fork-choice result |
| confirmed | `best` at a stated confirmation depth | proof-of-work confirmation only; never present it as final |
| final | `fin` | no value before the node's first `fin` |
| block status | `fin` and `best` | `Finalized` if the block is at or below `fin`; `InBestChain`, with its confirmations, if it is on `best` above that; `NotInBestChain` otherwise, including unknown blocks |
| transaction status | the status of the block containing it | a mempool transaction has no block status |
| finality notifications | changes of `fin` | sent after `fin` is persisted |

Block and transaction status read `fin` and the best chain together, so they never report two different moments.

### Consensus must never read `fin`

Anything every node must compute identically comes from objective chain data.

<details>
<summary><strong>Rationale</strong>: why consensus must not read <code>fin</code></summary>

Honest nodes reach the same chain through different histories, so their `fin` values are only prefix-compatible, not equal. A validator set, a voting power or a slashfork membership read from `fin` would differ between honest validators at the same BFT height. Prefix compatibility is not enough; a consensus input needs a proof that every validator derives the same value.

</details>

### Roster for BFT height H

The roster, voting power and slashfork-driven membership for BFT height H are read from the bonds at `snapshot(B_{H-1})`, the snapshot of the decided TFC at H - 1. BFT agreement fixes that TFC, its snapshot is a function of its `headers_bc`, and the bonds at a PoW block are a function of that block's ancestry, so every validator that holds those blocks derives the same set. The snapshot generally lies above `fin`, because `fin` advances only once a PoW block citing the TFC is best, and it may be off the best chain, so it is read from the synced chain leading to `bft_final_snapshot` (section 11).

### Staking rewards

An objective per-block trigger, not `fin` (section 14).

### PoW-tip state

Ordinary ledger state at the best tip. Staking transactions in a block are validated against their own chain.
