<a id="section-10"></a>

## 10. KINDS OF FINALITY AND WHICH LEDGER STATE IS CURRENT

### BFT finality (`bft_final_snapshot`)

The snapshot of the newest decided TFC. It is objective, and possibly on a chain the node does not consider best, for any length of time.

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

Consensus must never read `fin`. Anything every node must compute identically comes from objective chain data:

<details>
<summary><strong>Rationale</strong>: why consensus must not read <code>fin</code></summary>

Honest nodes reach the same chain through different histories, so their `fin` values are only prefix-compatible, not equal.

</details>

### Roster for BFT height H

the bonds at `snapshot(B_{H-1})`, the snapshot of the decided TFC at H - 1. BFT agreement fixes that TFC, so every validator derives the same set. It is generally above `fin` and may be off the best chain, so it is read from the synced chain leading to `bft_final_snapshot` (section 11).

### Staking rewards

an objective per-block trigger, not `fin` (section 14).

### PoW-tip state

ordinary ledger state at the best tip. Staking transactions in a block are validated against their own chain.
