# Activation

The BFT chain has no external genesis. Every node starts it deterministically from proof-of-work
state alone, and nothing about genesis is received from the network or agreed by a separate
process. The ZIP defines this in [Activation
stages](../../zips/draft-shieldedlabs-crosslink-finality.md#activation-stages) and [BFT
genesis](../../zips/draft-shieldedlabs-crosslink-finality.md#bft-genesis).

## Three heights

Three heights bring the chain into being: the activation height of Crosslink's network upgrade, and
two at offsets from it, built on the staking period $P$ and the staking day window $D$ (see
[Bonds](../staking/bonds.md)):

| Stage | Height | Crosslink test network |
|---|---|---|
| $h_0$ | The activation height | 17,280 |
| $h_1$ | $h_0 + P + D$ | 38,016 |
| $h_2$ | $h_0 + 3P / 2$ | 43,200 |

The test network's $P$ is 17,280 blocks, five days, and its $D$ is 3,456.

- **$h_0$** is the first block under Crosslink's rules, so the first that may carry a staking action.
  Below it every rule is Zcash's. It is a multiple of $P$, so it opens a staking day.
- **$h_1$** is the first block after the staking day that begins at $h_0 + P$ has ended, so every bond
  created in that day counts in the stake at $h_1$. That stake selects the roster of BFT height 1.
- **$h_2$** is halfway through the staking period that begins at $h_0 + P$. A block at height $h_2$ or
  below has the null fat pointer, and a block above it may name a TFC. The block at $h_2$ is the
  first to pay the staking subsidy (see [Rewards](../staking/rewards.md)).

The gap from $h_1$ to $h_2$ is longer than the reorganization limit that Zcash nodes enforce. By
the time any node reaches $h_2$, the block at $h_1$ is below the limit and so is the same on every
chain the node can follow. Every node computes the same roster from it and the same genesis TFC,
and Tenderlink's requirement that all finalizers share one view of the roster holds from
the first round without coordination. This is the bootstrap case of the general rule that the
roster is a function of objective proof-of-work state ([Finality and Ledger
State](finality-and-ledger-state.md#ledger-state)). The Mainnet values of the heights are open; the
ZIP leaves them as `TODO` lines under [Parameters](../../zips/draft-shieldedlabs-crosslink-finality.md#parameters).

## The first local finality

The first time a node's best chain contains a block at height $h_2$, the node sets its local
finality to the ancestor of that block at height $h_1$, stores it, and starts the BFT chain. Every
block at or below $h_1$ is then final for the node. A node that syncs from genesis does the same
when it reaches $h_2$, and arrives at the same local finality as one that was running at the time.
A reorganization of the block at $h_2$ can change that block but not the block at $h_1$, so it
does not change this local finality. Below $h_2$ local finality has no value, and every chain
contains it.

## The genesis TFC

The genesis TFC is the same on every node. It has BFT height 0 and no parent, the $\sigma$ headers
that follow $h_1$, and so the block at $h_1$ as its snapshot. It carries the slash forks that the
network's configuration schedules at BFT height 0. It is decided without votes: its fat pointer
names it at height 0 and round 0 and carries no signatures.

The first TFC the finalizers vote on is BFT height 1. Its roster is the roster at the block at
$h_1$, and its voting keys are the hot keys in force there. A finalizer with no hot key in force at
that block has no seat. The TFC at height 1 may name the block at $h_1$ as its snapshot again, which
Linearity allows for a child of the genesis TFC.

If the roster of BFT height 1 is empty, because no stake is bonded to a finalizer with a hot key at
the block at $h_1$, no TFC after the genesis TFC is ever decided. Nothing later changes the roster
of height 1, so the chain continues as proof of work, with local finality at the block at $h_1$ and
the genesis TFC the only one a block can name.

## Upgrading

Crosslink is activated by a network upgrade, which also activates the transaction version that
carries staking actions and the block that carries a fat pointer. A node that has not
upgraded rejects the block at $h_0$, which has the upgrade's consensus branch ID and block
commitments, so it does not follow the upgraded network. The
network upgrade's name and height are open; see [Deployment](../../zips/draft-shieldedlabs-crosslink-finality.md#deployment).
