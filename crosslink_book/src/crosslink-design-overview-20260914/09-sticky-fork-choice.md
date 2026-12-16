<a id="part-iii"></a>

# PART III — WHAT FINALITY MEANS HERE

<a id="section-9"></a>

## 9. STICKY FORK CHOICE

Every node, and in particular every miner, must choose a best chain given information from both chains.

<details>
<summary><strong>Rationale</strong>: alternatives on the spectrum, and the <em>TFL Book</em>'s fork-choice discussion</summary>

#### Raw work (Crosslink 2's unmodified fork choice)

Most work wins. A node can follow a heavier chain that excludes its own finalized block. The finalized point is then left on an abandoned branch.

Raw Crosslink 2 keeps the underlying rule, a [highest-work valid chain](https://github.com/daira/tfl-book/blob/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2/src/design/crosslink/construction.md#L245-L260). Its validity rules [constrain each block relative to the TFC that block cites](https://github.com/daira/tfl-book/blob/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2/src/design/crosslink/construction.md#L686-L693), and a chain can keep citing an older, still-valid TFC, so raw fork choice does not require the best chain to contain the node's `fin`. The Book's honest miner ["must not use information from the BFT protocol"](https://github.com/daira/tfl-book/blob/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2/src/design/crosslink/construction.md#L705-L716) beyond the consensus rules when choosing among valid chains.

#### Follow the latest BFT snapshot (the *TFL Book*'s "Questions" rule)

The best chain must extend the snapshot of the newest final TFC in view. That point need not be on any chain the node has selected, nor `σ`-confirmed in one. The Book's author concludes: ["Probably not. I don't know how to repair the safety and liveness arguments."](https://github.com/daira/tfl-book/blob/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2/src/design/crosslink/questions.md#L44-L52)

That page is partly historical. It [analyses Last Final Snapshot on its own](https://github.com/daira/tfl-book/blob/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2/src/design/crosslink/questions.md#L7-L9); the potential-changes section says its argument [was made for a protocol without Linearity](https://github.com/daira/tfl-book/blob/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2/src/design/crosslink/potential-changes.md#L346); and part of the discussion [relies on the Finality Depth rule and Stalled Mode](https://github.com/daira/tfl-book/blob/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2/src/design/crosslink/questions.md#L38), which this design omits. The Book does not revisit the rule with Linearity in place. The reason it gives is that an analysis treating the BFT protocol as possibly subverted [can say nothing useful about `snapshot(B)`](https://github.com/daira/tfl-book/blob/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2/src/design/crosslink/questions.md#L48-L50).

#### How sticky fork choice relates to the Questions rule

The two rules differ in their floor. The Questions rule uses `snapshot(B)` for the newest final TFC `B` in view. Sticky fork choice uses `fin`, which advances only to `candidate(best)`, a point on the node's own best chain at or below `prune_σ(best)`.

Under Final Agreement and Linearity, `fin ⪯ snapshot(B)`: `fin` is at or below the snapshot of some final TFC, and the snapshots of final TFCs lie on one chain. Every chain containing `snapshot(B)` then contains `fin`, so sticky fork choice refuses a subset of the chains the Questions rule refuses. Without Linearity the two floors can conflict, and neither set of refused chains contains the other.

With Last Final Snapshot as well, every chain that sticky fork choice refuses ends in a block whose last final TFC is strictly older than the one from which `fin` was last advanced. Suppose `fin` was advanced from a chain with last final TFC `F`, so `fin ⪯ snapshot(F)`. A chain `new` with `F ⪯bft LF(new)` has `snapshot(F) ⪯ snapshot(LF(new))` by Linearity, and `snapshot(LF(new)) ⪯ new` by Last Final Snapshot, so `new` contains `fin`. The refused chains are therefore stale-context chains, as in the adversary strategy the Questions page describes.

Three statements in the Book bear on sticky fork choice:

- Its honest-production instruction excludes using BFT information beyond the consensus rules to choose among valid chains. Sticky fork choice uses `fin`.
- Its liveness analysis [attributes its tractability to leaving the PoW fork choice unmodified](https://github.com/daira/tfl-book/blob/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2/src/design/crosslink/security-analysis.md#L15-L23), in contrast with Casper FFG, whose fork choice follows the justified checkpoint. Under sticky fork choice a node never switches to a chain with less work, and an advance of `fin` never causes a switch, because `fin` advances only along the current chain. A node can instead refuse a switch. The Book has no liveness argument for that.
- Its reason for "Probably not" is that nothing useful can be said about `snapshot(B)` once the BFT protocol may be subverted. Under sticky fork choice a subverted BFT protocol still cannot place `fin` off the node's best chain or above `prune_σ(best)`. It can choose when to finalize: a `σ`-confirmed prefix finalized before a Prefix Consistency failure would displace it is the branch the node keeps. The Book has no safety argument for that either.

</details>

### Sticky fork choice — our rule

The floor is the node's own `fin` (`local_finalized_tip`), not the BFT snapshot. A node holds `current`, its best chain, and `fin`. When a valid PoW chain `new` is in view, the node switches from `current` to `new` iff:

```text
fin ⪯ new
and ( work(new) > work(current)
      or ( work(new) = work(current) and tip_hash(new) > tip_hash(current) ) )
```

Equivalently: best = the heaviest chain that contains `fin`, with ties broken by the greater tip hash. The rule is temporal: the result depends on the node's `fin`, which is node-local memory, not only on the set of chains in view, and the set of eligible chains shrinks each time `fin` advances.

<details>
<summary><strong>Other details</strong>: why the pairwise switch selects the heaviest chain that contains <code>fin</code></summary>

`fin` only ever advances to `candidate(best)`, and `candidate(best) ⪯ best`, so the current chain always contains `fin`. A chain that contains `fin` now also contained every earlier `fin`, so it was eligible when it appeared and would have been switched to then if it were greater. The pairwise condition therefore selects the greatest chain, by work and then tip hash, among the chains that contain `fin`.

</details>

<details>
<summary><strong>Other details</strong>: the tie-break</summary>

Equal-work chains are ordered by tip hash, which is Zebra's tie-break. The Zcash protocol specification instead prefers the block received first.

</details>

### How `fin` moves

`fin` is never set from a BFT decision directly. On every change of best chain, the node computes, for its best tip `H`,

```text
candidate(H) := lca(snapshot(LF(H)), prune_σ(H))
```

where `LF(H)` is the TFC the tip's `context_bft` points at (section 5), and `prune_σ(C)` is C with its last `σ` blocks removed. Then:

```text
N := candidate(best)
if fin ⪯ N:
    fin := N
else:
    keep fin
    if N conflicts with fin:
        record a finalization safety hazard
```

So `fin` only advances along the node's own best chain, only to blocks the node has itself buried `σ` deep, and never backwards. A candidate that moves behind `fin` during a reorganization leaves `fin` unchanged and is not a hazard; that case is why `fin` is local state rather than a function of the tip. A hazard record carries the best chain and the history of `fin` back to the last update that was an ancestor of `N`. `fin` is therefore a node-local time series, and the node persists it, so it survives a restart. Under sticky fork choice the conflicting case never arises (Properties, below).

The walk that computes the candidate, with `σ` = 4 and best tip `P10`. Newer blocks are at the top, and each arrow points from a block to something it names:

```mermaid
graph TD
    subgraph bftChain ["BFT chain"]
        T6("TFC 6 · LF(P10)<br/>headers_bc =<br/>[P6, P7, P8, P9]"):::lf
        T5("TFC 5"):::bft
        T4("TFC 4"):::bft
        T3("TFC 3"):::bft
        T2("TFC 2"):::bft
        T1("TFC 1"):::bft
    end

    subgraph powChain ["PoW best chain"]
        P10(["P10 · best tip"]):::pow
        P9([P9]):::pow
        P8([P8]):::pow
        P7([P7]):::pow
        P6(["P6 · prune_σ(best)"]):::pow
        P5(["P5 · candidate(best) · fin"]):::candidate
        P4(["P4 · fin before this update"]):::pow
        P3([P3]):::pow
    end

    %% Parent links
    P10 --> P9 --> P8 --> P7 --> P6 --> P5 --> P4 --> P3
    T6 --> T5 --> T4 --> T3 --> T2 --> T1

    %% Crosslinks
    P10 -- context_bft --> T6
    T6 -.-> P9
    T6 -.-> P8
    T6 -.-> P7
    T6 -.-> P6
    T6 == snapshot ==> P5

    %% Styles defined in mermaid-common-styles.js and mermaid-styles.md
    classDef pow fill:#fff,stroke:#01579b,stroke-width:3px,color:#000
    classDef bft fill:#fff,stroke:#b71c1c,stroke-width:3px,color:#000
    classDef lf fill:#ffcdd2,stroke:#b71c1c,stroke-width:3px,color:#000
    classDef candidate fill:#ffeb3b,stroke:#01579b,stroke-width:3px,color:#000
    %% Define fin last, so that its border wins over the block style.
    classDef fin stroke:#8e24aa,stroke-width:7px
    class P5 fin
```

`P10` cites TFC 6. Its dotted arrows are the `σ` headers it carries, and its snapshot is the parent of the deepest one: `P5`. `prune_σ(best)` is `P6`. So `candidate(best) = lca(P5, P6) = P5`. `fin` was `P4`, an ancestor of `P5`, so `fin` := `P5`.

The update rule:

```mermaid
graph TD
    decision(["A BFT decision arrives"]):::input --> snap["bft_final_snapshot advances.<br/>fin does not move."]:::storage
    change(["The best chain changes"]):::input --> compute["candidate(best) =<br/>lca(snapshot(LF(best)), prune_σ(best))"]:::compute
    compute --> test{"Is fin the candidate<br/>or an ancestor of it?"}:::compute
    test -- yes --> advance["fin := candidate"]:::output
    test -- no --> hold["fin stays put"]:::storage

    %% Styles defined in mermaid-common-styles.js and mermaid-styles.md
    classDef input fill:#e1f5ff,stroke:#01579b,stroke-width:3px,color:#000
    classDef compute fill:#fff3e0,stroke:#e65100,stroke-width:2px,color:#000
    classDef output fill:#e8f5e9,stroke:#1b5e20,stroke-width:3px,color:#000
    classDef storage fill:#fce4ec,stroke:#880e4f,stroke-width:2px,color:#000
```

[A Visual Guide to Finality and Fork Choice](../guides/finality-and-fork-choice.md) draws the reorg cases.

<details>
<summary><strong>Rationale</strong>: why the candidate is clamped to <code>prune_σ</code></summary>

The clamp puts `candidate(H)` on `H`'s own chain and no later than `prune_σ(H)`. When the `σ` headers of `LF(H)` are all ancestors of `H`, the last of them is at or below `parent(H)`, so `snapshot(LF(H))` is at least `σ` + 1 blocks below `H` and the clamp does not bind. It binds when the headers lie on another chain that extends past `H`'s own: for example a short side chain whose blocks sit just above `snapshot(B)` and cite a TFC `B` whose `σ` headers continue on a different, longer chain. Last Final Snapshot admits such a block, since `snapshot(B)` is its ancestor. Without the clamp, a node whose best chain is that side chain would finalize `snapshot(B)` while its own chain buried that block only one or two deep.

That matters only when the BFT protocol is subverted. A subverted BFT protocol can decide a TFC whose headers come from any chain with valid proof of work, including one the adversary mined privately, and so can name as its snapshot a block that an honest node has seen only shallowly on a branch about to be abandoned. With the clamp, a node finalizes a block only once its own best chain has buried it `σ` deep, so under proof of work's Prefix Consistency every honest best chain keeps that block, and honest `fin` values stay compatible without any assumption about the BFT protocol. Without it, a subverted BFT protocol alone could give honest nodes conflicting `fin` values.

The Book's [Local fin-depth lemma](https://github.com/daira/tfl-book/blob/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2/src/design/crosslink/construction.md#L490-L495) states the bound: for a node `i` honest at time `t`, there is a time `r ≤ t` with `fin_i^t ⪯ prune_σ(best_i^r)`. Take `r` as the last time `fin` changed, or genesis if it never has. At `r > 0`, `fin` was set to `candidate(best^r)`, and `candidate(H) ⪯ prune_σ(H)` because an lca is an ancestor of both of its arguments. At genesis both sides are the genesis block. The Book combines the lemma with Prefix Agreement at depth `σ` to argue Assured Finality, which requires honest nodes' `fin` values at arbitrary times to be prefix-compatible, not equal at the same moment.

The Book says the clamp ["ensures that the candidate is at least σ‑confirmed"](https://github.com/daira/tfl-book/blob/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2/src/design/crosslink/construction.md#L510-L517), and the same passage ends with a TODO to choose between the clamp and a stronger Last Final Snapshot rule. This design adopts the clamp as written.

</details>

### The ratchet, step by step

- A decision arrives. It advances `bft_final_snapshot` (the snapshot of the newest decided TFC), which may be on a side chain. My `fin` does not move yet.
- A PoW block on my best chain cites that decision in its `context_bft`. Once that block is my best tip, `fin` ratchets up to its candidate. I will never again switch to a chain lacking it.
- A side chain carries newer decisions. I sync it anyway, store its blocks and decisions outside the finalized state, and track bonds along it (I need that for the roster, section 11). Under Linearity it contains my `fin`, so it stays eligible.
- If it ever has more work than my chain, I switch, on work alone. `fin` then ratchets to that chain's candidate.
- A heavier chain that forks below my `fin`: I refuse it, whatever its work. This refused switch is the only observable sign of a finality conflict.

<details>
<summary><strong>Implementation detail</strong>: logging finality conflicts, and Zebra's reorg-depth commit</summary>

A refused switch is logged; a persisted hazard record is still TODO.

Caveat: Zebra also commits blocks at reorg depth (`MAX_BLOCK_REORG_HEIGHT`). If my best chain runs that far past the fork to `bft_final_snapshot`, the depth commit conflicts with it and I can never switch back. Under Linearity my branch then never finalizes again until I resync.

[Finality in Zebra Crosslink](../FINALITY.md#implementation-in-zebra-crosslink) describes the implementation.

</details>

### Properties

These follow from the definitions of `candidate` and `fin` and the switch condition.

- `fin ⪯ best` holds on the node at all times. A `fin` left behind on a branch the best chain no longer contains, as under raw fork choice, does not arise.
- The conflicting-candidate case of the update never occurs: `candidate(best)` and `fin` both lie on the best chain, so they are comparable, and the hazard record is never written. Its observable counterpart is a refused switch: a chain in view with more work than `current` that excludes `fin`.
- The rule selects a different chain from raw work-based fork choice only when a chain with more work than `current` excludes `fin`. By the Local fin-depth lemma, `fin` was in `prune_σ` of this node's best chain at some earlier time, so the raw choice would displace a prefix that was `σ`-confirmed in the node's own earlier best chain. Where no such chain is in view, the two rules select the same chain.
- `candidate(H) ⪯ snapshot(LF(H))` and `candidate(H) ⪯ prune_σ(H)` for every `H`, because an lca is an ancestor of both of its arguments; with Last Final Snapshot both lie on `H`, so `candidate(H)` is the lower of the two. The BFT protocol can therefore move `fin` only to blocks the node had already selected by work and `σ`-confirmed; it cannot move the node onto a chain it did not select. While the BFT protocol is stalled or withholding, `fin` is frozen and selection above it is the raw work rule.
- The node never switches to a chain with less work than `current`, and an advance of `fin` never causes a switch.

Sticky fork choice and Linearity constrain different points. Sticky fork choice keeps `fin` on the best chain; Linearity keeps each final snapshot on or after the previous one. `fin` lies at or below the newest final snapshot, so a reorganization that forks between the two is admitted by sticky fork choice and then leaves finality on the new branch waiting (section 4, Linearity and PoW reorganizations).

<details>
<summary><strong>Rationale</strong>: why this rule</summary>

BFT does not choose the chain. It only ratchets a floor under the work rule, and only to points my own work-selected chain already has `σ` deep. An advance of `fin` never causes a switch. The rule departs from raw work only when a heavier chain excludes `fin`. By construction that would displace a prefix `σ`-confirmed on my own earlier best chain. While BFT is stalled or withholding, `fin` is frozen and selection above it is plain most-work, so PoW stays the Schelling point.

Restricting the best chain to chains that contain `fin` preserves the finalized prefix for each node that enforces it. It does not by itself prove global agreement, network progress, or Prefix Consistency for unfinalized blocks, and a node with no eligible chain that progresses gives up local liveness. With no Stalled Mode, raw fork choice would let a dominant branch that cannot be finalized carry ordinary spends without limit, all of them past `fin`; sticky fork choice keeps a node off such a branch, at the cost of that node's liveness whenever the dominant chain excludes its `fin`.

</details>

<details>
<summary><strong>Other details</strong>: what this rule does not buy</summary>

- No bound on the gap between `fin` and the tip, and no protection against a dominant miner withholding finality progress (section 10).
- A partition in which only one side can finalize past the fork leaves that side permanently unwilling to switch to the other.
- The *TFL Book* has no safety or liveness proof for this rule. Its liveness argument relies on unmodified fork choice.

</details>

<details>
<summary><strong>Other details</strong>: behaviour by situation</summary>

Each case compares sticky fork choice with raw work-based fork choice. Statements under *With Linearity* assume the BFT protocol's Final Agreement and the Linearity rule, which this design enforces. Statements under *Without Linearity* show what the rule prevents.

- *Candidate regression with `fin` still on the heavier chain.* Both rules switch to the heavier chain.
- *Heavier chain forked below `fin`.* Under raw fork choice the node follows the heavier chain and `fin` stays behind on the other branch. Under sticky fork choice the node stays on the branch containing `fin`, and its tip advances only as fast as hash rate on that branch extends it. No amount of work on the other branch changes this; only a change to `fin` from outside the protocol would.
  - *With Linearity:* no final snapshot can move onto the heavier branch past the branch point. Under raw fork choice the node's `fin` stays frozen while that branch is its best chain. Under sticky fork choice `fin` can keep advancing if the BFT protocol finalizes the branch the node holds.
  - *Without Linearity:* the BFT protocol can finalize snapshots on the heavier branch. Under raw fork choice `candidate(best)` then conflicts with `fin`, the node records a hazard, and `fin` stays frozen. Under sticky fork choice `candidate(best)` is at or below the branch point, so `fin` freezes without a hazard record; the event is visible only as the refused switch.
- *Partition while `fin` is frozen on every node.* Every chain extending the common `fin` is eligible, so selection is by work on both sides. After the partition heals, nodes converge on the heavier chain under either rule, provided no node's `fin` moved past the fork point.
- *Partition in which one side advances `fin`.* Side A holds enough stake for the BFT protocol to decide and advances `fin` past the fork point; side B does not. After the partition heals, A-side nodes never switch to B's chain, whatever its work. B-side nodes switch to A's chain once it has more work than theirs, since it contains their `fin`. While B's branch has more work, the nodes stay split along the partition. B's blocks cannot advance B-side `fin` past the fork point using A's decisions: with Last Final Snapshot they cannot cite them, and without it their candidate is clamped to the fork point. How often this arises, and how many nodes land on each side, depends on how stake and hash rate are distributed across the partition. Under raw fork choice all nodes follow the heavier branch.
  - *With Linearity:* later final snapshots stay on A's branch, so B-side `fin` never passes the fork point and B-side nodes can always still switch to A. Under raw fork choice, if B is heavier, finality stays stalled until B's branch is abandoned. A partition lasting more than Zebra's reorg depth puts the fork point below the B-side depth commit, and the B-side node then cannot switch (implementation detail above).
  - *Without Linearity:* if the BFT protocol later finalizes a snapshot on B's branch, B-side nodes advance `fin` past the fork point on B. From then on neither side switches, whatever the work, and neither records a hazard, because each side's candidate from the other branch is clamped below its own `fin`. Under raw fork choice every node follows the heavier branch, and nodes whose `fin` lies on the other branch record a hazard once the candidate passes the branch point.
- *Order of observation.* Suppose a lighter branch carries final snapshots past the fork point and a heavier branch does not. A node that processes the lighter branch first, for example during sync, advances `fin` into it and then refuses the heavier branch. A node that processes the heavier branch first keeps `fin` at or below the fork and does not switch to the lighter branch until it has more work. Under raw fork choice both nodes end on the heavier branch.
  - *With Linearity:* no later final snapshot can move onto the heavier branch past the fork point. The two nodes stay on different branches until the finalized branch has more work; miners whose nodes follow the heavier branch keep extending it. The node that processed the heavier branch first then switches to the finalized branch, which contains its `fin`, unless its best chain first runs past the fork point by more than Zebra's reorg depth (implementation detail above). That takes a branch that out-mines the finalized one across the reorg depth: a hash-rate majority, or a partition with most hash rate on the heavier side.
  - *Without Linearity:* the heavier branch can later gain final snapshots past the fork point as well. A node that processed it first then advances `fin` into it, and the two nodes stay on different branches whatever the work.
- *Conflicting finality.* Each `fin` lies on `prune_σ` of its own node's earlier best chain, so two conflicting `fin` values require those best chains to have diverged at depth `σ`, a Prefix Consistency failure. Under raw fork choice both nodes follow the heavier chain, and the node whose `fin` it excludes records a hazard once the candidate passes the branch point. Under sticky fork choice each node keeps the branch containing its own `fin`, whatever the work on the other, and neither records a hazard.
  - *With Linearity:* conflicting `fin` values also require a Final Agreement failure, because every `fin` is at or below the snapshot of a final TFC and those snapshots lie on one chain.
  - *Without Linearity:* conflicting `fin` values need no Final Agreement failure; the partition case above is an example.

</details>
