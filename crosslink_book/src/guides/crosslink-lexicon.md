# A Visual Lexicon of Crosslink

The notation of [Trailing Finality](../zips/draft-shieldedlabs-crosslink-finality.md#terminology), drawn. $A \preceq B$ means that block $A$ is an ancestor of block $B$ or equal to it. $\mathrm{lca}(A, B)$ is the newest block that is an ancestor-or-equal of both. $H\lceil^k$, also written $\mathsf{prune}_k(H)$, is the ancestor of $H$ that is $k$ blocks below it.

## The Last Final Snapshot Rule

> **Last Final Snapshot rule:** if the fat pointer of a proof-of-work block $H$ is not null, then $\mathsf{snapshot}(\mathsf{LF}(H)) \preceq H$.

> For a TFC $B$, $\mathsf{snapshot}(B)$ is the parent of the first proof-of-work header $B$ carries. The snapshot of the genesis TFC is given under [BFT genesis](../zips/draft-shieldedlabs-crosslink-finality.md#bft-genesis).

> For a proof-of-work block $H$, $\mathsf{LF}(H)$ is the TFC that the fat pointer of $H$ names.

A TFC names its snapshot by the parent hash of its deepest header, so the snapshot is the block just below the headers the TFC carries, and the headers are not part of it.

```mermaid
graph TD
  %% Node Categories
  classDef protocol stroke-width:1px
  class powProto,bftProto protocol;

  classDef pow stroke-width:1px
  classDef powAlt stroke:grey,stroke-width:1px,stroke-dasharray:2,2
  classDef bft stroke-width:2px
  classDef elidedNode stroke-width:0px,fill:none

  %% Nodes
  subgraph powProto [Proof of Work blocks]
    B0(["`$$B_0$$`"]):::pow
    B1(["`$$B_1$$`"]):::pow
    B2(["`$$B_2$$`"]):::pow
    B3(["`$$B_3$$`"]):::pow

    B2alt(["`$$B_2'$$`"]):::powAlt
    B1alt(["`$$B_1'$$`"]):::powAlt
  end

  subgraph bftProto [Trailing Finality Certificates]
    TFC_0("`$$TFC_0$$`"):::bft
    TFC_1("`$$TFC_1$$`"):::bft
    TFC_2("`$$TFC_2$$`"):::bft
  end

  %% "Out of view" node indicators:
  powDots(["…"]):::elidedNode
  bftDots(["…"]):::elidedNode

  %% PoW Edges
  B3 --> B2
  B2 --> B1
  B1 --> B0
  B0 --> powDots

  B2alt --> B1alt
  B1alt --> B0

  %% TFC sequence
  TFC_2 --> TFC_1
  TFC_1 --> TFC_0
  TFC_0 --> bftDots

  %% Snapshots
  TFC_2 == snapshot ==> B2
  TFC_1 == snapshot ==> B0
  TFC_0 == snapshot ==> powDots
```

## The Candidate

> For a proof-of-work block $H$ whose fat pointer is not null, define $$\mathsf{candidate}(H) = \mathrm{lca}\big(\mathsf{snapshot}(\mathsf{LF}(H)),\ \mathsf{prune}_\sigma(H)\big).$$

The candidate is the lower of two blocks on the chain of $H$: the snapshot of the TFC that $H$ cites, and the block $\sigma$ below $H$. A node finalizes only blocks that its own best chain has buried $\sigma$ deep, whatever the BFT chain decided. A block whose fat pointer is null has no candidate.

## Local Finality

> **Rule L1.** Whenever its best chain changes, a node computes $N = \mathsf{candidate}(H)$ for the tip $H$ of the new best chain, if $H$ has one. If $\mathsf{fin} \preceq N$, the node sets $\mathsf{fin} := N$. Otherwise $\mathsf{fin}$ is unchanged.

[A Visual Guide to Finality and Fork Choice](./finality-and-fork-choice.md) draws this rule at work as the best chain changes.
