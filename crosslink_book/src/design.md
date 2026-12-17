# Design

This part explains how Crosslink works and why it is built that way. It has one chapter for each ZIP, in the ZIPs' order: [Trailing Finality](design/trailing-finality.md), [Bounded Tendermint](design/bounded-tendermint.md), [Staking](design/staking.md), [Slash Forks](design/slash-forks.md) and [Network Protocol](design/network-protocol.md). A reader new to Crosslink should first read [Crosslink in Brief](design/crosslink-in-brief.md); the chapters then build on one another in that order.

The chapters are written for a reader who wants to understand the protocol. They give the reasoning behind each rule, work through examples and scenarios, and state each rule informally with a link to the ZIP section that defines it. They never restate a rule exactly. The [Specification](zips.md) is the authority on what a rule says, and where a chapter and a ZIP differ, the ZIP is right.

The Concepts part argues about the design as a whole, from its [Security Properties](concepts/security-properties.md) to its [Incentives Model](concepts/incentives-model.md). The [Guides](guides/tour.md) draw the ideas, and the [Glossary](glossary.md) defines each term once.

## Notation

The chapters use the notation of [Trailing Finality](zips/draft-shieldedlabs-crosslink-finality.md#terminology).

- $\mathsf{prune}_k(C)$, also written $C\lceil^k$, is $C$ with its last $k$ blocks removed, with the genesis block as the floor.
- $A \preceq B$ means that block $A$ is an ancestor of block $B$ or equal to it, and $A \prec B$ means $A \preceq B$ and $A \neq B$. $\mathrm{lca}(A, B)$ is their last common ancestor. Blocks $A$ and $B$ conflict when neither is an ancestor of the other.
- Comparisons are on the proof-of-work chain unless a trailing finality certificate (TFC) is named, and then on the BFT chain.
- $\sigma$ is the confirmation depth, $\mathsf{fin}$ a node's local finality, and $\mathit{best}$ its best chain.
- An execution fixes which events happen and when, and times are totally ordered. A node is honest at time $t$ if it has followed the protocol up to and including $t$. $\mathit{best}_i^t$ and $\mathsf{fin}_i^t$ are node $i$'s best chain and local finality at time $t$.

Finalizer, bond, roster and the other terms of the protocol are in the [Glossary](glossary.md).
