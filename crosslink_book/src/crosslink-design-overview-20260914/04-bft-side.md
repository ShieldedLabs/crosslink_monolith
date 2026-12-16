<a id="section-4"></a>

## 4. THE BFT SIDE: TFCs AND σ

The unit of the BFT chain is a TFC. Each non-genesis TFC carries `headers_bc`: exactly `σ` PoW headers, deepest first. The block it finalizes (its "snapshot") is not among them. It is the parent of the first header, named by that header's parent hash. So the `σ` headers are the confirmations above the snapshot, and the snapshot is `σ`-confirmed by construction.

```text
snapshot(B) := the PoW genesis block      if B is the genesis TFC
            := parent(B.headers_bc[0])    otherwise
```

`σ` is a protocol parameter.

<details>
<summary><strong>Implementation detail</strong>: the prototype's value of <code>σ</code></summary>

The prototype sets `σ` = 4. This value has not been checked for security or performance.

</details>

### TFC validity rules

Beside the BFT protocol's own rules, a TFC `B` is valid only if:

- **Tail Confirmation:** `B.headers_bc` is `σ` consecutive PoW headers, each naming the one below it as its parent and each carrying valid proof of work, and the deepest names as its parent a block the validator holds.
- **Strict Linearity:** `snapshot(parent(B)) ≺bc snapshot(B)`, unless `parent(B)` is the genesis TFC. Final snapshots move strictly forward along one PoW chain, so a TFC never repeats its parent's snapshot. The exemption keeps the first TFC valid when its snapshot is the PoW genesis block, which is also the genesis TFC's snapshot.

Tail Confirmation is objective: every validator checks the same headers the same way, whatever its own best chain. A validator must hold the snapshot; it never needs the blocks behind the headers. A proposal whose snapshot it does not hold is not yet determinable (section 5).

<details>
<summary><strong>Rationale</strong>: why validators need the snapshot but not the blocks behind the headers</summary>

The headers are the proposer's best chain at proposal time, and the PoW chain may orphan them afterwards, after which no node can serve their blocks. The headers' own proof of work is the evidence of work a TFC carries. The snapshot is what the TFC finalizes, so a validator must hold it, with its ancestry, to place it on a chain.

</details>

<details>
<summary><strong>Rationale</strong>: why Linearity is strict</summary>

The *TFL Book*'s Linearity is non-strict, `snapshot(parent(B)) ⪯bc snapshot(B)`, and its honest proposer repeats its parent's headers when its own tail would break Linearity, because the underlying BFT protocol might need a minimum proposal rate. Tendermint does not: its nodes can all wait while none of them holds a valid proposal. Proof of work does not stop, so the wait ends with the next PoW block on a chain that contains the parent's snapshot. A repeated snapshot finalizes nothing new, so repeating would not end the wait sooner.

Strict Linearity also rate-limits the BFT chain: it decides at most one TFC per new PoW snapshot, and anything a TFC carries, such as `do_not_include_until_bc_height`, waits for the PoW chain to advance.

</details>

### PoW block validity rules

Beside Zcash's existing rules, a PoW block `H` is valid only if:

- **Valid Context:** the TFC that `H.context_bft` names is valid.
- **Extension:** `LF(parent(H)) ⪯bft LF(H)`, where `LF(H)` is the TFC that `H.context_bft` points at (section 5). A block never cites an older TFC than its parent does.
- **Last Final Snapshot:** `snapshot(LF(H)) ⪯bc H`. The snapshot of the TFC a block cites lies on the block's own chain.

Checking Last Final Snapshot takes a PoW → PoS → PoW lookup: resolve the pointer to its TFC, take the TFC's snapshot, and place it on the chain. A block whose snapshot is not yet known is deferred, not rejected.

There is no Finality Depth rule and no Stalled Mode (section 10).

<details>
<summary><strong>Implementation detail</strong>: block templates</summary>

Block templates apply the same tests, so a miner is never handed a TFC it could not include.

</details>

<details>
<summary><strong>Rationale</strong>: what Linearity and Last Final Snapshot each contribute</summary>

The *TFL Book*'s [informal safety argument](https://github.com/daira/tfl-book/blob/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2/src/design/crosslink/construction.md#L587-L594) uses the two rules as follows:

- **Linearity, with the BFT protocol's Final Agreement,** puts the snapshots of final TFCs on one PoW chain, which the Book says implies Assured Finality without any safety assumption about proof of work.
- **Last Final Snapshot, with the `σ` carried headers,** makes each candidate final snapshot a `σ`-confirmed prefix of the observer's best chain, so proof of work's Prefix Agreement gives safety without any assumption about the BFT protocol.
- **Together** they remove the sanitization of ledgers that Snap-and-Chat and Crosslink 1 needed ([potential changes, lines 320–371](https://github.com/daira/tfl-book/blob/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2/src/design/crosslink/potential-changes.md#L320-L371)).

The Book's safety section is [marked as not updated for Crosslink 2](https://github.com/daira/tfl-book/blob/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2/src/design/crosslink/security-analysis.md#L52-L54), and [a later edit](https://github.com/daira/tfl-book/blob/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2/src/design/crosslink/security-analysis.md#L281) says Linearity so far contributes to security only heuristically. These arguments are sketches, not proofs.

</details>

### Which TFC a PoW block cites

An honest miner chooses `H.context_bft` by the *TFL Book*'s [context-selection procedure](https://github.com/daira/tfl-book/blob/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2/src/design/crosslink/construction.md#L705-L716): among eligible valid TFC tips, a longest chain, with ties broken by final-snapshot score and then by hash. That is behaviour, not validity: reusing the parent's `context_bft` always satisfies the rules above. With no Finality Depth rule, this procedure is the only thing that makes a miner advance its context (section 10).

### Honest proposal

An honest proposer carries the `σ`-block tail of its own best chain, if that tail satisfies Strict Linearity against the parent TFC. Otherwise it makes no proposal, and starts no proposal timeouts, until a new PoW block makes one possible. It makes no proposal at all until its best chain is at least `σ` + 1 blocks long.

A decision at PoW tip T therefore finalizes T - `σ`. Each decision advances the snapshot by however many PoW blocks arrived since the last decision, and jumps several blocks when decisions are slow.

Honest proposal is behaviour, not a validity rule: a validator cannot tell whether the carried headers were the proposer's best-chain tail.

<details>
<summary><strong>Other details</strong>: the rolling window is inherent</summary>

This rolling window is how the construction already works; it does not depend on incentives.

</details>

<details>
<summary><strong>Implementation detail</strong>: our proposer's clamp and when it declines</summary>

- Our proposer clamps the snapshot to at most 40 blocks above the previous final snapshot. When the clamp binds, the proposal is a window of the best chain ending below its tip rather than its tail. The window still satisfies Tail Confirmation. The clamp is a proposer heuristic, not part of Crosslink 2 and not a validity rule: no validator checks it, so a proposal that advances further is still valid.
- Beside the Strict Linearity case, it also makes no proposal when the candidate would not improve on the last final snapshot, and when a PoW reorganization lands between reading the tip and reading the tail.

</details>

### Linearity and PoW reorganizations

Let `B` be the newest final TFC. Linearity requires every later final snapshot to extend `snapshot(B)`. When a node's best chain reorganizes onto a branch that forks below `snapshot(B)`, the tail of that branch fails Linearity, so proposers on that branch make no proposal. Last Final Snapshot admits a block `H` on that branch only if `snapshot(LF(H))` lies on the branch, so `H` cannot cite `B` or any later final TFC, and `candidate(H)` (section 9) stays at or below the fork point. Finality for nodes on that branch resumes when a chain containing `snapshot(B)` becomes their best chain again. Under honest proposal at every PoW block, `snapshot(B)` sits about `σ` blocks below the proposer's tip, so a reorganization slightly deeper than `σ` reaches this case.

### Finality lag

A proposer at tip T carries headers T - `σ` + 1 through T, so the decided TFC's snapshot is T - `σ`. On the proposer's chain, the first PoW block that can cite that decision is T + 1, and only if its template was built after the decision arrived; then `candidate(T + 1)` = T - `σ`. So local finality trails the best tip by at least `σ` + 1 blocks in steady state. Every PoW block built from a template that predates the latest decision cites an older TFC and adds one more block of lag, and a decision that takes longer than a PoW block interval adds more.
