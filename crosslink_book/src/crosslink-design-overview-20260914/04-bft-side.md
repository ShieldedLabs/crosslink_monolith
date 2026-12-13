<a id="section-4"></a>

## 4. THE BFT SIDE: TFCs AND σ

The unit of the BFT chain is a TFC. Each non-genesis TFC carries `headers_bc`: exactly `σ` PoW headers, deepest first. The block it finalizes (its "snapshot") is not among them. It is the parent of the first header, named by that header's parent hash. So the `σ` headers are the confirmations above the snapshot, and the snapshot is `σ`-confirmed by construction.

`σ` is a protocol parameter.

<details>
<summary><strong>Implementation detail</strong>: the prototype's value of <code>σ</code></summary>

The prototype sets `σ` = 4. This value has not been checked for security or performance.

</details>

### Two TFC validity rules concern `headers_bc`:

- **Tail Confirmation:** the headers are the `σ`-block tail of a bc-valid chain.
- **Linearity:** each snapshot is equal to or descends from the parent TFC's snapshot. Final snapshots only move forward along one PoW chain.

A validator must download and validate the PoW blocks under those headers, not just check the headers' work. Tail Confirmation requires a bc-valid chain, and a proposal whose snapshot the node cannot resolve cannot be validated yet.

<details>
<summary><strong>Rationale</strong>: why validators fetch the blocks, not just the headers</summary>

Headers alone do not establish validity. The trade-off is accepted: finalization waits on the validators receiving those blocks. Tail Confirmation is objective all the same: `σ` consecutive headers ending at a bc-valid block form that block's tail, whatever the validator's own best chain is.

</details>

### Inclusion Depth

A PoW block at height P may cite (via `context_bft`) a TFC whose snapshot is at height F only if P >= F + `σ` + 1: the `σ` carried headers F+1 ..= F+`σ`, then the carrier. This is a bc-block validity rule, beside Valid Context, Extension and Last Final Snapshot. Checking it takes a PoW -> PoS -> PoW lookup: resolve the pointer to its TFC, take the TFC's snapshot, look up its height. A block whose snapshot is not yet known is deferred, not rejected.

<details>
<summary><strong>Implementation detail</strong>: block templates</summary>

Block templates apply the same test, so a miner is never handed a TFC it could not include.

</details>

### Rolling, not batch

An honest proposer carries the `σ`-block tail of its own best chain. If that tail would break Linearity (e.g. after a PoW reorg below the last final snapshot), it repeats its parent's headers instead. A decision at PoW tip T therefore finalizes T - `σ`. Each decision advances the snapshot by however many PoW blocks arrived since the last decision. It repeats the snapshot when no block arrived and jumps several blocks when decisions are slow.

<details>
<summary><strong>Other details</strong>: the rolling window is inherent</summary>

This rolling window is how the construction already works; it does not depend on incentives.

</details>

<details>
<summary><strong>Implementation detail</strong>: deviations from the <em>TFL Book</em>'s honest proposer</summary>

- Our proposer clamps the snapshot to at most 40 blocks above the previous final snapshot. When the clamp binds, the proposal is a window ending below the tip. That still satisfies Tail Confirmation. The clamp is a proposer heuristic, not part of Crosslink 2 and not a validity rule.
- Where the honest proposer would repeat its parent's headers, ours makes no proposal. It declines when the tail would break Linearity, when the candidate would not improve on the last final snapshot, and when a PoW reorg lands between reading the tip and reading the tail. How often a proposer should repeat instead is not yet decided. Both are proposer behavior, not validity rules: a validator cannot tell whether the headers were the proposer's best-chain tail.

</details>

### Finality lag

By the Inclusion Depth rule, the first PoW block that can cite a decision at tip T (snapshot T - `σ`) is T + 1, and only if its template was built after the decision arrived. So local finality trails the best tip by at least `σ` + 1 blocks in steady state. Stale templates and slow decisions add more.
