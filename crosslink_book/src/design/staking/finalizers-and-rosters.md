# Finalizers and Rosters

A finalizer is a participant that votes in Tenderlink. This page explains how a participant becomes one, what its stake is, and how the chain picks the finalizers who vote and the finalizers who are paid commission. The rules are in the [Finalizers](../../zips/draft-shieldedlabs-crosslink-staking.md#finalizers) and [Rosters](../../zips/draft-shieldedlabs-crosslink-staking.md#rosters) sections of the Staking ZIP.

## Becoming a finalizer

A finalizer is identified by an identity derived from its cold key, and it hands out a finalizer address: the hash of its cold key and an intent secret that only its cold seed gives, to which the identity commits. A bond can be delegated only through an address, so nobody can delegate to an existing identity through an address its finalizer did not make. The address's work stamp refuses all but about one in a million corrupted or mistyped addresses, and every address made for another chain.

There is no registry. A key is a finalizer at a block if an active bond targets it or it holds finalizer rewards, and it stops being one when neither is true. The finalizer's voting key is a hot key that its cold identity key puts in force and can rotate (see the [finalizer keys and signatures](../../zips/draft-shieldedlabs-crosslink-finality.md#finalizer-keys-and-signatures)).

Crosslink has no internal web of trust. Which provider or organisation runs a finalizer is something users judge outside the protocol, from attestations that Zcash organisations publish.

## Stake and voting power

A finalizer's stake at a block is the sum of the values of the active bonds delegated to it, plus its finalizer rewards (see [Rewards](./rewards.md)). Unbonding, withdrawn and burned bonds do not count. Its voting power at a BFT height is its stake at the snapshot that selects the roster for that height. Every percentage of finalizers in the protocol is a percentage of stake, never a head count, so a threshold is always a fraction of the stake the roster holds.

## Two rosters

The protocol keeps two rosters, both the finalizers with the most stake, up to a fixed size. Ties go to the larger finalizer key. They differ because they serve different ends.

- **The voting roster** decides who votes at a BFT height. It must be fixed before the height begins and must not depend on anything a node has merely seen, so that every node checks a certificate against the same voters. It is read from the stakes at the snapshot of the previous height's TFC, so it is a function of finalized chain state and of the slash fork rules in force, and every node that agrees on the snapshot agrees on the roster. A finalizer whose hot key is not in force, and a finalizer that a slash fork has terminated, is left out.
- **The rewards roster** decides who is paid finalizer commission in a block. It follows the stake of the block itself, after that block's staking actions, so commission follows stake without waiting for a certificate. It leaves nobody out for keys or slash forks.

Rewards, both commission and the yield of bonds, are therefore weighed by the stake on the proof-of-work chain at each block, whether or not that block is final yet.

<details>
<summary>Alternatives and questions: which stake rewards are weighed by</summary>

- **Why not weigh rewards by finalized stake?** New bonds would then earn only once finality reached them. Finalizers able to halt finality could keep new bonds out and protect their own share from dilution. Weighed by the current block, a new bond earns at once and halting gains them nothing.
- **Why not use one roster for both?** Votes need a roster that every node can fix before a BFT height starts, so it has to come from a finalized snapshot. Pay has no such need.
- **Can a finalizer be paid without voting?** Yes, while the two rosters differ. That usually lasts only until a snapshot catches up. It lasts longer in a stall, and for a finalizer with no hot key in force.
- **Do nodes still agree on every reward?** Yes. The weights are a function of the block and its ancestors, so every node on the same chain computes the same shares.
- **What does a reorganization do?** It replaces the rewards of the removed blocks with those of the new ones, as it does with mining rewards.

</details>

The size limit exists so that a round of Tenderlink has a bounded number of parties. It is not a reward or a penalty, and a finalizer beyond the limit is simply inactive: it votes nowhere and its signature counts in no certificate. If fewer finalizers than the limit have stake, the roster holds all of them, and every threshold is a fraction of the stake the roster holds.

### An example

Let the roster size be 2 and the stakes at the snapshot be A with 50, B with 30 and C with 28. The roster is A and B. Had a bond of value 5 been redelegated from B to C in the snapshot's own block, the stakes would be 50, 25 and 33, and the roster A and C. Had the redelegate landed one block later, the snapshot would not show it and the roster would still be A and B. If B and C both held 30, the one with the larger key would take the second seat.

### What follows from reading the roster from a snapshot

Because a height's roster is read from the TFC below it, a stall in the BFT chain freezes the roster: it changes only when a TFC is decided. Stake that moves during a stall changes the rewards roster, which follows the chain, and not the voting roster. A roster can change by any number of seats from one height to the next, since a finalizer enters at the first height whose snapshot shows it among the top and leaves at the first whose snapshot does not. If at the snapshot every stake is zero, the previous height's stakes carry forward, so the chain keeps running through a period in which every bond is unbonded.

## No scoring of votes

Peers agree on the decision of a height but not on exactly which votes made up its quorum (see [BFT Protocol](../bft-protocol.md)), so the protocol cannot reward or punish individual votes. Every finalizer in the rewards roster is paid by stake in every block, and nobody is punished automatically. Punishment is a social process, carried out by slash forks (see [Slash Forks](../slash-forks.md)).
