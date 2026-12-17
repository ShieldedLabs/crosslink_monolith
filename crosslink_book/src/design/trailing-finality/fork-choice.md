# Fork Choice and Local Finality

Every node, and in particular every miner, chooses a best chain from what it knows of both chains.
This page explains the rule that does it, the sticky fork choice, and the quantity it rests on, a
node's local finality. The ZIP defines both in [Fork
choice](../../zips/draft-shieldedlabs-crosslink-finality.md#fork-choice). [A Visual Guide to
Finality and Fork Choice](../../guides/finality-and-fork-choice.md) draws the reorganization cases.

## Sticky fork choice

A node holds a best chain and a local finality, $\mathsf{fin}$: the block it treats as final. The
best chain always contains $\mathsf{fin}$. When another valid chain comes into view, the node
switches to it exactly when the chain contains $\mathsf{fin}$ and has more work than the best chain.
Between chains of equal work the node keeps the one it saw first, as Zcash nodes do. In words, the
node never follows a chain that excludes the block it treats as final, and never follows one that
has no more work than its own.

The best chain is therefore the chain with the most work among those that contain $\mathsf{fin}$.
The rule is temporal. Its result depends on $\mathsf{fin}$, which is the node's own memory, so two
nodes that see the same chains in a different order can rest on different chains until one chain
that contains both of their local finalities has more work than the other.

A BFT decision never changes the best chain directly. It can change which block a fat pointer
names, and so the candidate of a chain, below.

Proof of work keeps choosing the chain. The BFT chain only raises a floor, and only to blocks the
node's own work-selected chain has buried $\sigma$ deep, so a decision never causes a switch. The
rule differs from following the most work alone only where a heavier chain excludes $\mathsf{fin}$.
Following the most work alone would let a node abandon a block it has reported as final, so a node
refuses such a chain and gives up its own liveness for as long as that chain dominates. While the
BFT chain stalls, $\mathsf{fin}$ stays where it is and selection above it is plain most-work.

## How local finality moves

$\mathsf{fin}$ is never set from a BFT decision directly. Whenever the best chain changes, by one
block or by a reorganization, the node looks at the tip $H$ of the new best chain. If the fat
pointer of $H$ is not null, the node computes the candidate of $H$: the lower of two blocks, the
snapshot of the TFC that $H$ names and the block $\sigma$ below $H$. If $\mathsf{fin}$ is the
candidate or an ancestor of it, $\mathsf{fin}$ moves to the candidate. Otherwise $\mathsf{fin}$
stays. A node stores $\mathsf{fin}$ durably before it reports a change, and keeps it across
restarts.

So $\mathsf{fin}$ only moves forward along the node's own best chain, only to blocks that its own
chain has buried $\sigma$ deep, and never backwards. A candidate can lie behind $\mathsf{fin}$ after
a reorganization, since a block on the new chain may name an older TFC. That leaves $\mathsf{fin}$
unchanged and is no fault. It is the reason $\mathsf{fin}$ is state that the node keeps and not a
function of the tip: an application must not see the temporary rollback, and when the decided TFCs
lie on one chain, the candidate rolls forward again along the same path.

The ZIP defines a record, the finalization safety hazard, for the case where the candidate of a new
best chain conflicts with $\mathsf{fin}$. It marks a failure of the assumptions behind Assured
Finality. The visible sign of a conflict in normal operation is a refused switch.

### A worked example

Let $\sigma = 4$, let $P_n$ be the block at height $n$ of one chain, and let $\mathsf{fin} = P_4$.

```mermaid
graph TD
    subgraph bftChain ["BFT chain"]
        T6("TFC 6, named by P10<br/>headers: P6, P7, P8, P9"):::lf
        T5("TFC 5"):::bft
        T4("TFC 4"):::bft
    end

    subgraph powChain ["Proof-of-work best chain"]
        P10(["P10 · best tip"]):::pow
        P9([P9]):::pow
        P8([P8]):::pow
        P7([P7]):::pow
        P6(["P6 · block 4 below the tip"]):::pow
        P5(["P5 · candidate · new fin"]):::candidate
        P4(["P4 · fin before"]):::pow
        P3([P3]):::pow
    end

    P10 --> P9 --> P8 --> P7 --> P6 --> P5 --> P4 --> P3
    T6 --> T5 --> T4

    P10 -- fat pointer --> T6
    T6 -.-> P9
    T6 -.-> P8
    T6 -.-> P7
    T6 -.-> P6
    T6 == snapshot ==> P5

    classDef pow fill:#fff,stroke:#01579b,stroke-width:3px,color:#000
    classDef bft fill:#fff,stroke:#b71c1c,stroke-width:3px,color:#000
    classDef lf fill:#ffcdd2,stroke:#b71c1c,stroke-width:3px,color:#000
    classDef candidate fill:#ffeb3b,stroke:#01579b,stroke-width:3px,color:#000
    classDef fin stroke:#8e24aa,stroke-width:7px
    class P5 fin
```

- TFC 5 carries $P_4, P_5, P_6, P_7$, so its snapshot is $P_3$. Its child, TFC 6, carries $P_6, P_7,
  P_8, P_9$, so its snapshot is $P_5$, a strict descendant of $P_3$ as Linearity requires.
- The best tip is $P_{10}$ and names TFC 6. The block four below it is $P_6$, and the candidate
  is the lower of $P_5$ and $P_6$, which is $P_5$. Since $P_4$ is an ancestor of $P_5$,
  $\mathsf{fin}$ moves to $P_5$.
- A branch $Q_8, Q_9, Q_{10}$ forks from $P_7$ and has more work than $P_8, P_9, P_{10}$. It contains
  $P_5$, so the node switches. $Q_{10}$ names TFC 5, because the miner of $Q_8$ had seen only TFC 5.
  The candidate of $Q_{10}$ is $P_3$. Since $P_5$ is not an ancestor of $P_3$, $\mathsf{fin}$ stays
  $P_5$: the candidate moved backward and finality did not.
- A branch $R$ forks from $P_4$ and has more work than the best chain. It does not contain
  $P_5$, so the node refuses it. The refused switch is the only visible sign of the conflict.

The ZIP gives the same example under [Worked
example](../../zips/draft-shieldedlabs-crosslink-finality.md#worked-example).

### Why the candidate stops at the block $\sigma$ below the tip

The snapshot a block names lies on the block's own chain, but it need not be $\sigma$ deep on that
chain. It is $\sigma$ deep when the carried headers of the TFC are all ancestors of the block. It
is shallower when the headers lie on another chain that extends past the block's own, for example a
short side chain whose blocks sit just above a snapshot and name a TFC whose headers continue on a
different, longer chain.

A subverted BFT protocol can decide a TFC whose headers come from any chain with valid proof of
work, including one that an adversary mined privately, and so can name as a snapshot a block that an
honest node has seen only shallowly on a branch about to be abandoned. Taking the lower of the two
blocks guarantees that a node finalizes only blocks its own best chain has buried $\sigma$ deep.
Under proof of work's agreement at depth $\sigma$, every honest best chain keeps such a block, and
honest local finalities stay compatible without any assumption about the BFT protocol. The clamp
rarely binds in practice.

## The ratchet in practice

- A decision arrives. The snapshot of the newest decided TFC advances, and it may lie on a side
  chain. $\mathsf{fin}$ does not move yet.
- A block on the node's best chain names that decision. When that block is the best tip,
  $\mathsf{fin}$ moves up to its candidate, and the node never again switches to a chain without it.
- A side chain carries newer decisions. The node syncs it anyway, tracking the bonds along it,
  because it needs them for the roster ([Finality and Ledger State](finality-and-ledger-state.md)).
  By Linearity the side chain contains $\mathsf{fin}$, so it stays eligible. If it ever has more
  work than the best chain, the node switches on work alone and $\mathsf{fin}$ then moves to that
  chain's candidate.
- A heavier chain forks below $\mathsf{fin}$. The node refuses it, whatever its work.

## What the rule does and costs

- The best chain contains $\mathsf{fin}$ at all times.
- A BFT decision can move $\mathsf{fin}$ only to a block the node's own chain had already selected by
  work and buried $\sigma$ deep. It cannot move the node onto a chain the node did not select.
- The node never switches to a chain with less work than its own, and an advance of $\mathsf{fin}$
  never causes a switch.
- No bound limits the distance from $\mathsf{fin}$ to the tip, and a dominant miner can withhold
  progress of finality at no cost in validity. [Finality and Ledger
  State](finality-and-ledger-state.md#the-finality-gap) says why.
- A node whose $\mathsf{fin}$ excludes a dominant chain stays on its own branch and gives up
  liveness for as long as that chain dominates.

Two situations show how the rule behaves.

**A partition in which one side finalizes.** Side A holds enough stake for the BFT chain to decide
and moves $\mathsf{fin}$ past the fork point. Side B does not. After the partition heals, A-side
nodes never switch to B's chain, whatever its work. B-side nodes switch to A's chain once it has
more work than theirs, since it contains their $\mathsf{fin}$, and until then the nodes stay split
along the partition. B's blocks cannot move B-side $\mathsf{fin}$ past the fork point using A's
decisions, since they cannot name them. Linearity keeps later snapshots on A's branch. How many
nodes land on each side depends on how stake and hash rate are distributed across the partition.

**Order of observation.** Suppose a lighter branch carries decisions that move $\mathsf{fin}$ past
the fork point and a heavier branch does not. A node that processes the lighter branch first, for
example while syncing, moves $\mathsf{fin}$ into it and then refuses the heavier branch. A node that
processes the heavier branch first keeps $\mathsf{fin}$ at or below the fork and switches to the
lighter branch once it has more work. Under Linearity no later snapshot is on the heavier branch
past the fork point.

### The reorganization limit

Zcash nodes enforce a limit on how deep a reorganization may go, and this applies on top of the
rule above. A node does not switch to a chain that forks deeper below its tip than the limit
allows. If a node's best chain has run past the fork to the chain that leads to the newest decided
snapshot by more than the limit, the node cannot follow the BFT chain. Linearity then puts every
later snapshot on the other chain, so a finalizer in this state fails the voting condition for
every proposal and votes for none. The node keeps validating and extending its own chain with
$\mathsf{fin}$ unchanged, and reports the condition to its operator. It rejoins by obtaining a chain
that contains the newest decided snapshot, as a new node does. A node syncs the chain that leads to
that snapshot whether or not it is the best chain, and holds the bonds along it.

### Two TFCs at one BFT height

Two different TFCs at one BFT height, each with a valid fat pointer, require that the two quorums
overlap in more than one third of the stake and that every member of the overlap signed precommits
for both. Bounded Tendermint assumes that fewer than one third of the stake does so.

What a node knows when it holds two such TFCs:

- Two precommits by one finalizer for different values at one height and round are equivocation. A
  node checks it from the two fat pointers and the roster. Blocks do not carry it and no rule
  punishes it automatically. Whether to terminate the finalizers involved is a judgement for a
  [slash fork](../slash-forks.md).
- $\mathsf{fin}$ does not depend on which of them a node holds.
- The roster of the next height is read from the snapshot of the TFC at this height, so nodes that
  disagree on which TFC counts derive different rosters from there on.

A block that names a TFC at the same BFT height as its parent's TFC, but a different one, is
invalid. Which TFC chain a node follows under a TFC fork, and whether it accepts a block that names
a TFC it did not store, is open. The ZIP leaves it as a `TODO` under [Conflicting trailing finality
certificates](../../zips/draft-shieldedlabs-crosslink-finality.md#conflicting-trailing-finality-certificates).
