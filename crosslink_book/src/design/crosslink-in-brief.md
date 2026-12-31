# Crosslink in Brief

Crosslink adds a proof-of-stake BFT (Byzantine fault tolerant) layer whose only job is to finalize the proof-of-work chain. It does not carry the ledger, and it does not choose the chain: proof of work does both. The layer periodically reaches agreement that a specific proof-of-work block is final, and every node refuses to follow a chain that excludes such a block.

Zcash is a proof-of-work chain, and proof of work gives only probabilistic finality. Near the tip, competing blocks race and small reorganizations are routine, and no depth makes a block certain. The rest of the design is arranged so that:

- the agreement has teeth, because nodes do not reorganize past it;
- proof of work stays the primary system, so that if the BFT layer fails, the network decays gracefully to plain proof of work;
- stake is genuinely at risk, so finalizers can be held to account;
- everything is done privately, as Zcash requires; and
- the whole is robust to malicious peers.

Most specific choices in the Design part follow from one of these five aims.

## The two chains

Crosslink has two chains, and each refers to the other.

- The proof-of-work chain is Zcash's, with one new part in each block, the fat pointer. It names a trailing finality certificate (TFC) by hash, and the finalizers whose signatures decided it. The signatures travel beside the block.
- The BFT chain is a sequence of TFCs, one for each BFT height. A TFC names its parent TFC, carries a fixed number of proof-of-work headers, and finalizes the block just below them, its snapshot. Those headers are evidence that the snapshot already lies under that many blocks of work.

All ledger state, bonds and rosters included, lives on the proof-of-work chain, and every economic effect is computed from what that chain can see through the fat pointer. See [Trailing Finality](../design/trailing-finality.md).

## Finality as a ratchet

Nodes follow the sticky fork choice: most work still picks the best chain, but only among chains that contain the block the node has finalized. A node's local finality moves forward and never back, so finality is a ratchet. It moves when a block on the node's best chain cites a decision of the BFT chain and that decision's snapshot is buried deep enough on that chain. If the BFT chain stalls, proof-of-work blocks, rewards and transactions continue and local finality stays where it is. See [Fork Choice and Local Finality](../design/trailing-finality/fork-choice.md).

## Finalizers and stake

The BFT participants are finalizers, who run [Tenderlink](../design/bft-protocol.md) to decide each TFC. Anyone can delegate stake to a finalizer by creating a bond from shielded funds. A bond has a fixed denomination and is controlled by a key of its own, so it does not link to the holder's other funds. At each BFT height the voting roster, the largest finalizers by stake, votes, and a quorum is more than two thirds of the voting power. See [Staking](../design/staking.md).

Every block pays a staking subsidy of half the subsidy that remains after the funding streams, whatever the state of finality: a tenth goes to finalizers as commission, and the rest to bonds in proportion to their value. See [Rewards](../design/staking/rewards.md).

## Accountability

The protocol cannot agree on who voted for what, so it does not slash automatically. When users judge that finalizers have failed, they adopt a slash fork: a hard fork, named in their nodes' configuration, that terminates those finalizers and burns the bonds delegated to them. The prospect of the burn is the deterrent, and delegators who see misbehavior early can move their bonds away first. See [Slash Forks](../design/slash-forks.md).

## The network

Nodes talk over an encrypted, authenticated transport, relay blocks and transactions by pull, and sync decided TFCs in ranges, with one proof in place of the finalizers' old signatures. Finalizers exchange BFT messages on a channel that block transfers cannot delay. See [Network Protocol](../design/network-protocol.md).
