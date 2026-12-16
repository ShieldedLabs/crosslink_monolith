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

### The genesis pair

The genesis TFC carries no headers, and its snapshot is the PoW genesis block. The PoW genesis block names the genesis TFC as its context. Neither reference can be a hash, since each block would contain the other's hash, so the definition of `snapshot` fixes the genesis TFC's snapshot, and the genesis block's context is fixed by definition. Both sides know from the start that neither genesis block can be rolled back.

### TFC validity rules

Beside the BFT protocol's own rules, a TFC `B` is valid only if:

- **Tail Confirmation:** `B.headers_bc` is `σ` consecutive PoW headers, each naming the one below it as its parent and each carrying valid proof of work, and the deepest names as its parent a block the validator holds.
- **Strict Linearity:** `snapshot(parent(B)) ≺bc snapshot(B)`, unless `parent(B)` is the genesis TFC. Final snapshots move strictly forward along one PoW chain, so a TFC never repeats its parent's snapshot. The exemption keeps the first TFC valid when its snapshot is the PoW genesis block, which is also the genesis TFC's snapshot.

Tail Confirmation is objective: every validator checks the same headers the same way, whatever its own best chain. A validator must hold the snapshot; it never needs the blocks behind the headers. A proposal whose snapshot it does not hold is not yet determinable (section 5).

<details>
<summary><strong>Rationale</strong>: why validators need the snapshot but not the blocks behind the headers</summary>

The headers are the proposer's best chain at proposal time, and the PoW chain may orphan them afterwards, after which no node can serve their blocks. The headers' own proof of work is the evidence of work a TFC carries. The snapshot is what the TFC finalizes, so a validator must hold it, with its ancestry, to place it on a chain.

An honest validator usually holds the snapshot already. If it does not, its best chain is more than `σ` blocks behind the honest proposer's, which Prefix Consistency (below) rules out for a well-connected node. Headers rather than bare hashes let a validator check the proof of work and the difficulty adjustment locally before it fetches any block, which limits what a flood of bogus proposals can cost it. A node need not store headers that overlap the ones its parent TFC carries.



</details>

<details>
<summary><strong>Rationale</strong>: why Linearity is strict</summary>

A BFT protocol whose liveness needs proposers to propose at a minimum rate would need Linearity to be non-strict, `snapshot(parent(B)) ⪯bc snapshot(B)`, so that a proposer whose own tail breaks Linearity could still repeat its parent's headers. Tendermint has no such need: its nodes can all wait while none of them holds a valid proposal. Proof of work does not stop, so the wait ends with the next PoW block on a chain that contains the parent's snapshot. A repeated snapshot finalizes nothing new, so repeating would not end the wait sooner.

Strict Linearity also rate-limits the BFT chain: it decides at most one TFC per new PoW snapshot, and anything a TFC carries, such as `do_not_include_until_bc_height`, waits for the PoW chain to advance.

TODO: A liveness argument for strict Linearity.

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

The two rules give safety by two independent routes (assumptions and goals below):

- **Linearity, with the BFT protocol's Final Agreement,** puts the snapshots of decided TFCs on one PoW chain, because the snapshots along the BFT chain increase and Final Agreement puts every honest node's decided TFCs on that one BFT chain. Every local finality lies at or below one of those snapshots, so Assured Finality follows without any safety assumption about proof of work.
- **Last Final Snapshot, with the `σ` carried headers,** makes each candidate final snapshot a `σ`-confirmed prefix of the observer's own best chain, so proof of work's Prefix Agreement gives Assured Finality without any assumption about the BFT protocol.
- **Together** they remove the sanitization that a design with unrelated snapshots needs. If successive final snapshots could lie on different PoW chains, the finalized ledger would have to be assembled from their concatenation, deleting transactions that became invalid, such as double spends. That changes block contents and heights and breaks the guarantee that a finalized transaction is a transaction of the chain. Here the finalized ledger is a prefix of one PoW chain, unmodified, and every consensus rule on transactions applies unchanged.

Linearity also stops a proposal whose headers fork from a much earlier block, where the difficulty could have been far lower, and it limits the disruption a subverted BFT protocol can cause, since the finalized chain is a PoW chain and its safety is no worse than proof of work's own. It is relative to the parent TFC's snapshot, whether or not that TFC is final in any particular context, because it must hold whenever the parent becomes final.

The arguments are in the Finality ZIP's [Security argument](../zips/draft-shieldedlabs-crosslink-finality.md#security-argument).

</details>

### Which TFC a PoW block cites

An honest miner chooses `H.context_bft` among the decided TFCs it holds that satisfy Extension against its parent: it takes one on a longest BFT chain. Which one it takes where two decided TFCs stand at one BFT height, which only a subverted BFT protocol allows, is open (GitHub issue #537). That is behaviour, not validity: reusing the parent's `context_bft` always satisfies the rules above. Because no rule bounds the distance to the snapshot, this procedure is the only thing that makes a miner advance its context (section 10).

The miner chooses among valid chains by the rules above and by work, and by nothing else from the BFT protocol. Any further constraint on its choice would let an adversary that subverts the BFT protocol steer the best chain in ways the safety argument does not cover. Sticky fork choice (section 9) is the one place where finality enters chain selection, and only through `fin`, which advances along the node's own best chain.

### Honest proposal

An honest proposer carries the `σ`-block tail of its own best chain, if that tail satisfies Strict Linearity against the parent TFC. Otherwise it makes no proposal, and starts no proposal timeouts, until a new PoW block makes one possible. It makes no proposal at all until its best chain is at least `σ` + 1 blocks long, since a shorter chain cannot supply `σ` headers above a snapshot. At exactly `σ` + 1 blocks the snapshot is the PoW genesis block, which the genesis exemption of Strict Linearity admits.

A decision at PoW tip T therefore finalizes T - `σ`. Each decision advances the snapshot by however many PoW blocks arrived since the last decision, and jumps several blocks when decisions are slow.

Honest proposal is behaviour, not a validity rule: a validator cannot tell whether the carried headers were the proposer's best-chain tail.

<details>
<summary><strong>Other details</strong>: the rolling window is inherent</summary>

This rolling window is how the construction already works; it does not depend on incentives.

</details>

<details>
<summary><strong>Implementation detail</strong>: our proposer's clamp and when it declines</summary>

- Our proposer clamps the snapshot to at most 40 blocks above the previous final snapshot. When the clamp binds, the proposal is a window of the best chain ending below its tip rather than its tail. The window still satisfies Tail Confirmation. The clamp is a proposer heuristic, not a validity rule: no validator checks it, so a proposal that advances further is still valid.
- Beside the Strict Linearity case, it also makes no proposal when the candidate would not improve on the last final snapshot, and when a PoW reorganization lands between reading the tip and reading the tail.

</details>

### Honest voting

A finalizer considering a proposal first takes the headers it carries into its view: it checks their proof of work and difficulty, then fetches and validates the blocks behind them. For each block it fetches, the TFC that block cites may need validating if it is new, and that TFC's own headers likewise. Three things keep this bounded. The checks that need no chain data come first. A header chain that does not connect to a chain the finalizer already validated, or lacks valid proof of work, is dropped before any block is fetched, so the work is limited by how fast the network finds proof of work. And Linearity means one PoW chain, with short side branches, covers a whole BFT chain.

It then votes for the proposal only if:

- **Valid proposal criterion.** The proposal is a valid TFC.
- **Confirmed best-chain criterion.** `snapshot(P)` lies on its own best chain at least `σ` blocks below the tip.

The headers above the snapshot need not all lie on its best chain: the chain may fork after the snapshot. They must still be valid blocks, or its vote would be invalid. A finalizer for which the criteria do not yet hold withholds its vote, and votes if they come to hold before the step ends.

Validity is separate from voting because validity is objective and voting is not. A proposal that more than two thirds of the voting power signs is still not a valid TFC unless it meets the validity rules, and no honest node accepts it, even with a correct quorum certificate. That keeps the finalized chain safe against a flaw in the BFT protocol or its assumptions, even a complete break of the finalizer signature scheme, as long as proof of work holds.

Including the headers in the proposal helps the proposer, because it does not have to guess which blocks the finalizers hold; and it gives finalizers what they need to fetch. Without the headers, a proposer would propose only blocks it expects most finalizers to hold already, which raises finalization latency.

### Linearity and PoW reorganizations

Let `B` be the newest final TFC. Linearity requires every later final snapshot to extend `snapshot(B)`. When a node's best chain reorganizes onto a branch that forks below `snapshot(B)`, the tail of that branch fails Linearity, so proposers on that branch make no proposal. Last Final Snapshot admits a block `H` on that branch only if `snapshot(LF(H))` lies on the branch, so `H` cannot cite `B` or any later final TFC, and `candidate(H)` (section 9) stays at or below the fork point. Finality for nodes on that branch resumes when a chain containing `snapshot(B)` becomes their best chain again. Under honest proposal at every PoW block, `snapshot(B)` sits about `σ` blocks below the proposer's tip, so a reorganization slightly deeper than `σ` reaches this case.

### Finality lag

A proposer at tip T carries headers T - `σ` + 1 through T, so the decided TFC's snapshot is T - `σ`. On the proposer's chain, the first PoW block that can cite that decision is T + 1, and only if its template was built after the decision arrived; then `candidate(T + 1)` = T - `σ`. So local finality trails the best tip by at least `σ` + 1 blocks in steady state. Every PoW block built from a template that predates the latest decision cites an older TFC and adds one more block of lag, and a decision that takes longer than a PoW block interval adds more.

### Assumptions and goals

Safety is stated about executions in which certain properties hold. They are properties of an execution, not probabilities: the argument says that where they hold a bad outcome cannot happen, and whatever probability they fail with passes through to the outcome.

- **Prefix Consistency at depth `σ`** (proof of work). For all times `t ≤ u` and nodes `i`, `j` honest at `t` and `u` respectively, `prune_σ(best_i^t) ⪯ best_j^u`. A node's `σ`-confirmed prefix is never contradicted by any honest node later, itself included. It holds when honest nodes find blocks faster than an adversary and communicate reliably enough to act as one network racing it, so a lasting partition between honest nodes violates it. A node that cannot reach the network is treated as not honest.
- **Prefix Agreement at depth `σ`** (proof of work). For all times `t`, `u` and nodes `i`, `j` honest at `t` and `u`, `prune_σ(best_i^t)` and `prune_σ(best_j^u)` are comparable. Two honest nodes agree on their confirmed prefixes, whichever has seen more.
- **Final Agreement** (BFT). The TFCs that honest nodes ever hold as decided lie on one BFT chain.
- **One-third bound on non-honest voting** (BFT). For every BFT height, strictly fewer than one third of the voting power is ever cast non-honestly. Power is cast non-honestly if anyone but its holder casts it, if it is cast for two different proposals at one height, or if the holder's honest-voting rule forbids the vote. The bound counts every ballot of the whole execution, so a key compromised long after its height ended and used to vote for that height counts against it. Honest finalizers therefore keep their keys secret for good and delete a key when it is rotated out.
- **Assured Finality** (the goal). For all times `t`, `u` and nodes `i`, `j` honest at `t` and `u`, `fin_i^t` and `fin_j^u` are comparable.

Crosslink aims for Assured Finality under Prefix Agreement alone, and under Final Agreement alone. Final Agreement of the BFT protocol holds when the one-third bound does. The safety and liveness arguments are in the Finality ZIP's [Security argument](../zips/draft-shieldedlabs-crosslink-finality.md#security-argument).
