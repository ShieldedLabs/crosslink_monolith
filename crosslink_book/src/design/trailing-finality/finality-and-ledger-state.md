# Finality and Ledger State

This page explains what "final" means to a node, what a wallet is told, and which ledger state
consensus reads. The ZIP defines the rules in [Finality](../../zips/draft-shieldedlabs-crosslink-finality.md#finality)
and [Wallets and light clients](../../zips/draft-shieldedlabs-crosslink-finality.md#wallets-and-light-clients).

## The quantities a node tracks

| Quantity | What it is | Kind |
|---|---|---|
| Best chain | The chain [sticky fork choice](fork-choice.md) selects. | Node-local. |
| Candidate of a block | The lower of the snapshot of the TFC the block names and the block $\sigma$ below it. | A function of the block and its ancestry. |
| Local finality, $\mathsf{fin}$ | Moves to the candidate of the best tip; never backward. | Node-local. |
| BFT-final snapshot | The snapshot of the newest decided TFC the node holds. | The same on every node that holds the same TFCs. |

Two relations hold. Local finality is always on the best chain, and under Linearity and the
agreement of the BFT chain it is at or below the BFT-final snapshot, because it is at or below the
snapshot of some decided TFC and those snapshots lie on one chain.

The BFT-final snapshot is what a decision of the finalizers has finalized. It can remain off the
node's best chain indefinitely. The node switches to the chain containing the snapshot only when
Zcash fork choice selects it. Local finality is what the node itself treats as final. It reaches
the BFT-final snapshot only through the node's own best chain. A block that names the decision must
be on that chain, and the snapshot must be $\sigma$ deep on it.

No quantity of the protocol lies between the best tip and local finality. A block above local
finality is confirmed to a proof-of-work depth and is not final.

## The finality gap

The finality gap is the number of blocks of the best chain above local finality. The protocol
places no bound on it.

- A chain can fall behind in what it cites at no cost in validity, because naming the parent's TFC
  is always valid. While the BFT chain is live, local finality advances because miners name the
  latest decided TFC, which is behaviour and not a rule. A miner with enough hash rate to dominate
  the best chain can withhold progress of finality.
- Local finality trails the best tip by at least $\sigma + 1$ blocks in steady state. A proposer at
  tip $T$ finalizes the block at height $T - \sigma$, and the first block that can name that
  decision is $T + 1$. Every block built from a template that predates the latest decision names an
  older TFC and adds a block of lag, and a decision slower than a block interval adds more.
- During a stall of the BFT chain the best chain keeps accepting ordinary transactions, and their
  exposure to rollback grows with the gap.

A bound on the gap would stop the proof-of-work chain, or at least its spending, during every stall
of the BFT chain, since no citation can shorten the distance to a snapshot while no TFC is decided.
A halted chain has serious security problems, and any loss of best-chain liveness allows
tail-thrashing attacks on the unfinalized tail. An attacker who could stall the BFT chain would stop
the coin, which is a bigger harm than the lag a bound prevents. Crosslink therefore keeps the chain
and its spending live through every stall, and accepts the unbounded gap. An application that
wants more than confirmation depth and less than a stop has no view that is both available and
guaranteed to contain local finality except the best chain itself.

## What wallets and light clients are told

A node offers wallets these views:

| View | Value | Meaning |
|---|---|---|
| Best tip | The tip of the best chain. | The result of fork choice. |
| Confirmed | A block of the best chain at a stated depth. | Proof-of-work confirmation only. |
| Final | Local finality. | No value before the BFT chain starts. |
| Block status | Local finality and the best chain together. | Final if at or below local finality; in the best chain, with its confirmations, if above it; otherwise not in the best chain, which includes unknown blocks. |
| Transaction status | The status of its block. | A mempool transaction has no block status. |
| Notification | A change of local finality. | Sent after local finality is stored. |

Block and transaction status read local finality and the best chain at one moment, so an answer
never mixes two. A confirmed block is never presented as final, and a wallet shows confirmation
depth apart from finality.

A final block is not removed from its node's best chain, and any two honest nodes' final blocks are
prefix-compatible: one is an ancestor of the other, or they are equal. That holds under proof of
work's agreement at depth $\sigma$ alone. A node that is behind reports an ancestor of what a node
that is ahead reports, and only the reporting node has checked its statement. A confirmed block
promises what proof of work promises: as safe as the depth and the honest hash rate make it. It
conflicts with local finality only if proof of work's agreement at depth $\sigma$ has failed.

A node that has just started or been offline holds an old local finality. Every block at or below
it is still final, so what it reports is true, but a client that takes the node's word for the
present state would learn nothing recent. A node therefore reports finality only once it is
synced: its best chain contains a checkpoint block that its release names, its local finality is at
or above that block, and the time in the header of its local finality is recent. Until then it
reports confirmation only. The recency limit is undecided; the ZIP leaves it as a `TODO` under
[Finality for wallets](../../zips/draft-shieldedlabs-crosslink-finality.md#finality-for-wallets).

A light client holds a header chain. It can check, without trusting its server, the proof of work
and total work of the headers, that a header's commitments bind a given fat pointer, that a TFC
matches its fat pointer and links its headers to a snapshot on the client's chain, and, given the
roster and the hot keys in force, that the signers hold more than two thirds of the stake. It
cannot check local finality, which is a node's private memory, so "final" from a server is that
server's claim. What it can check is that a block is at or below the snapshot of a TFC whose fat
pointer is valid and bound by a header of its own best header chain. A client downloads about
$\sigma$ headers for each TFC it checks, and takes the roster and hot keys from the server. What
commitment would let it check those is open; see [Light client
protocol](../../zips/draft-shieldedlabs-crosslink-finality.md#light-client-protocol).

## Ledger state

Every change to ledger state is computed from proof-of-work blocks and the data they refer to. That
includes balances, bonds and rosters. A block at any height has one unambiguous ledger state, which a
node computes from the block's own ancestry. A hard fork by [slash fork](../slash-forks.md) changes
how the roster is computed, but within any one set of consensus rules the roster stays a function
of proof-of-work state.

Finality is the one fact about a block that is known only from a later block: one whose fat pointer
names a decided TFC with a snapshot at or above it. That later block shows that finalizers holding
more than two thirds of the stake signed for the snapshot. Whether the node treats the block as
final also depends on the node's own best chain, as described above.

### Consensus never reads local finality

Honest nodes reach the same chain through different histories, so their local finalities are
prefix-compatible and not equal. A roster, a voting power or a slash fork membership read from
local finality would differ between honest validators at the same BFT height, and prefix
compatibility is not enough for a consensus input: it needs a proof that every validator derives
the same value. So every quantity that all nodes must compute identically comes from objective chain
data. In particular:

- **Rosters.** The roster, voting power and slash fork membership for BFT height $H$ are read from
  the bonds at the snapshot of the TFC at height $H - 1$. BFT agreement fixes that TFC, its snapshot
  is a function of the headers it carries, and the bonds at a block are a function of its
  ancestry, so every validator that holds those blocks derives the same roster. The snapshot
  generally lies above local finality and may be off the best chain, so a node reads it from the
  synced chain that leads to the BFT-final snapshot. A stall of the BFT chain freezes the roster:
  the roster of the height awaiting a decision does not change, however the bonds change meanwhile.
  See [Finalizers and Rosters](../staking/finalizers-and-rosters.md).
- **Rewards.** Every proof-of-work block pays its rewards, whatever the state of finality (see
  [Rewards](../staking/rewards.md)).
- **Staking actions.** The actions in a block are validated against the chain of that block.
- **Withdrawals.** A withdrawal is valid only if the chain it extends has finalized enough, which a
  node reads from the TFCs the chain names and never from local finality (see
  [Bonds](../staking/bonds.md)).

The ZIP states the rules in [Ledger
state](../../zips/draft-shieldedlabs-crosslink-finality.md#ledger-state).
