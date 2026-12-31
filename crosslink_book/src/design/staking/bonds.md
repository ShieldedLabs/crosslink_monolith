# Bonds

A bond is how stake is delegated: an amount of ZEC locked and delegated to one finalizer, earning rewards, and controlled by a key of its own. This page follows a bond through its life, explains the staking calendar that batches the actions on it, and says why leaving takes two transactions. The rules are in the [Bonds](../../zips/draft-shieldedlabs-crosslink-staking.md#bonds) and [Staking actions](../../zips/draft-shieldedlabs-crosslink-staking.md#staking-actions) sections of the Staking ZIP.

## The life of a bond

```mermaid
graph TD

  Shielded_Funds["Shielded funds"] -->|"Create"| Active
  Finalizer_Rewards["Finalizer rewards"] -->|"Convert finalizer reward"| Active
  Active -->|"Redelegate"| Active
  Active -->|"Unbond"| Unbonding
  Unbonding -->|"Withdraw, once the unbond is final"| Shielded_Funds
  Active -->|"Slash fork"| Burned
  Unbonding -->|"Slash fork"| Burned
```

A bond is active or unbonding. An active bond is delegated to its target finalizer, counts in that finalizer's stake and earns rewards. An unbonding bond is delegated to nobody and earns nothing while it waits to be withdrawn. A bond ends when it is withdrawn, or when a slash fork burns it along with the other bonds delegated to the finalizers it terminates.

Bonds are atomic. They are never split or merged, and redelegate, unbond and withdraw act on the whole bond. The chain keeps a record of a bond until it ends, and its key can then name another bond.

A transaction carries at most one staking action, and a coinbase transaction carries none. Staking transactions take and pay value only in the Ironwood pool, so that they share one anonymity set and the value a staking action moves is the only link to the rest of the holder's funds.

## Creating a bond

A holder spends shielded funds in a transaction that carries a create action. The action names an amount, which must be a power of ten zatoshi, and a target finalizer through its finalizer address. The result is an active bond controlled by a key of its own, under BLINCS, the hash-based signature scheme of finalizers' keys.

The bond key is derived by the holder's wallet from a secret held for the account and from the terms of the creation: the target finalizer, the amount and a random salt that the action publishes. Three properties follow.

- Holding the key is holding the bond, so a bond can be operated anonymously, apart from the funds that created it.
- The salt makes the key depend on the terms, so one account can create identical bonds that nobody can link.
- A wallet restored from its seed alone finds its bonds by a detection tag that each create action carries, a hash keyed by the account's bond viewing key, which links the bond to nothing for anyone else.

The power-of-ten amount is privacy quantization: a bond cannot be recognised by its size. The value then grows with rewards, which every node computes. What stays public is the total delegated to each finalizer, because voting power is computed from it, and, at withdrawal, the bond's value.

A finalizer that wants to turn its commission into stake converts its finalizer rewards. A conversion turns them into a new active bond targeting that finalizer. The finalizer signs the conversion offline, and the amount need not be a power of ten, since it only relabels value that is already at stake.

## Redelegating

A holder can redelegate a bond to another finalizer at any time. A redelegate moves no value into or out of the staking pools, and stake must be able to leave a finalizer whenever its holder loses faith in it, so it has no calendar condition and does not reset the delay below. The action names both the finalizer the bond leaves and the finalizer it joins, which lets anyone recover the target of a bond at any earlier block by playing redelegates backwards. Slash forks rely on this to find the bonds they burn.

Every action on an existing bond names the bond's current transaction, the one that created it or last acted on it, in the manner of a spent output. Without this, a redelegate from one finalizer to another and back would make the first redelegate valid again.

<details>
<summary>Alternatives and questions: naming the current transaction</summary>

- **Why not a sequence number in each bond?** A counter would stop replays too, at the cost of a field in the bond's record. If a wallet's view of the bond is out of date, a number does not say which history the action was signed for. Naming a transaction does, and a conflict then looks like any double spend.
- **Why not make the bond an ordinary output?** An output has a fixed value, and a bond's value grows in every block without a transaction. The bond therefore has a record of its own, and borrows from outputs the rule that a thing is spent once.
- **Why is a signature needed as well?** The bond key's signature says who authorizes the action. The named transaction says which state of the bond the signature is for.
- **What if two actions name the same transaction?** The first in block order takes effect. The second then names a transaction that is not the bond's current one, and is invalid.
- **What happens in a reorganization?** An action whose named transaction is gone from the chain is invalid until that transaction is mined again.

</details>

## The staking calendar

Time is divided into staking periods, and the first window of each period is a staking day. A period is seven days and its staking day is one day, counted in blocks. Creating, unbonding and withdrawing are valid only in a staking day. This batches them with all other staking activity, so the timing of an action says less about who made it.

The staking action delay is one block longer than a staking day. A bond cannot be unbonded until the delay has passed since its creation, and cannot be withdrawn until the delay has passed since its unbond. Because the delay is longer than a staking day, the earliest unbond of a bond created in a staking day is the next staking day, and the earliest withdrawal of an unbond is the staking day after that.

For example, a staking period is 24,192 blocks and a staking day its first 3,456. A bond created at height 48,388, in the staking day that began at height 48,384, can be unbonded from height 72,576, the start of the next staking day, and withdrawn from height 96,768.

The calendar exists to keep stake slashable. A slash fork burns the bonds that were delegated to the terminated finalizers at any time in a window of blocks before its activation (see [Slash Forks](../slash-forks.md)). The delay guarantees that a bond still delegated when that window opens cannot be unbonded and withdrawn before the activation block.

## Leaving: unbond, then withdraw

An exit takes two staking actions, each in its own transaction, on two different staking days.

1. **Unbond.** The bond stops being delegated and stops earning, so its value is fixed at what it has accrued when the unbond lands. The chain moves that value from the delegated pool to the undelegated pool. The unbond names no amount, because a bond earns in every block until its unbond lands and its value depends on which block that is.
2. **Withdraw.** On a later staking day, once the delay has passed since the unbond and the chain has finalized a block after the unbond's block, the withdraw pays the bond's value into a shielded pool through ordinary shielded outputs. It names the value the unbond fixed, which the wallet reads from the chain.

The finality condition carries the guarantee of the calendar through finality stalls. A withdraw is judged against the newest TFC on the chain it extends, so a stall holds back every exit begun after finality last advanced, and the stake behind a stalled roster stays slashable while users decide what to do. A withdraw also never rests on an unbond that a rollback could undo. A chain that has finalized nothing holds every withdrawal.

### Why an exit takes two transactions

A withdraw has to name an amount because it pays into a shielded pool, whose outputs commit to their value when the transaction is built. The unbond alone cannot name one, because the value is not yet known. The two steps are therefore a consequence of what an exit must achieve, and a single transaction that ends a bond and pays it out would be simpler for owners and wallets. No such design keeps all of the following properties.

- **Tree order.** After each block, each shielded pool's note commitment tree is the tree after the previous block with the commitments of that block's own transactions' outputs appended, in transaction order. Light-wallet servers, scanners, explorers and indexers rely on it, and Zcash makes no exception to it.
- **One transaction.** The owner exits by sending a single transaction.
- **Finality.** The payout cannot be spent until the whole wait, finality included, has passed.
- **Pool neutrality.** The protocol sets aside no block space for staking transactions ahead of those of other pools.
- **Shielded payout.** The payout lands in a shielded pool.
- **Locality.** An exit affects only its own bond and payout: no other user's funds become unspendable, and no bond is delegated without its key's signature.
- **Miner neutrality.** Block producers build and prove nothing they did not choose to include, and carry nothing they are not paid for.
- **Bounded blocks.** What a block must carry and check has a fixed bound, however long finality has stalled.

The difficulty is when a shielded note becomes spendable. A spend proves its note's membership in a tree whose root is the final root of some earlier block, so a note is spendable from the first block whose final tree contains its commitment, and shielded pools have no maturity rule ([ZIP 213](https://zips.z.cash/zip-0213) declined one for shielded coinbase outputs to keep the consensus rules simple). If the exit lands in block T and the payout may first be spent in block R, the payout's commitment cannot enter the tree at T. That leaves four kinds of design, and each gives something up:

- **The commitment enters the tree at R** with no transaction in R that creates it: this breaks tree order, and every tool that derives a pool's tree from block transactions needs a special case. After a long stall the releases that waited for finality all come due at once, so bounding blocks needs a cap on releases per block.
- **A transaction in R creates the payout.** The owner can send it, which is the two-transaction design. The miner of R can build and prove it, which breaks miner neutrality and puts proving on the critical path of every block template. The chain can carry a complete release transaction prepared at T, but then a stall piles up releases that must either be unbounded, which breaks bounded blocks, or capped by setting aside block space, which breaks pool neutrality. Applying the release at a fixed time after T avoids the pile but breaks the finality property. Returning the bond to staking when finality has not arrived delegates it again without its owner's consent, to the finalizer it was leaving, during a stall, and breaks locality. In each of these designs the owner must also prove the payout before T is mined, when its exact value is unknown: it either names the value the bond would have in the next block and expires if the exit lands later, or names a lower bound and burns the rest.
- **The payout is not a shielded note**, for instance a transparent output locked until R. This breaks the shielded payout, and moving it into a shielded pool takes a second transaction anyway.
- **Every shielded spend waits for finality.** This breaks locality: during a stall every user's newly received shielded funds would freeze, where Crosslink keeps spending live through every stall.

Only two designs give up a single property: two transactions give up the single transaction, and deferred commitments with a cap give up tree order. Crosslink uses two transactions. The cost is one more transaction for the owner, which a wallet sends by itself once it becomes valid. After a stall, the withdraws that waited for finality become valid together, but as ordinary transactions they compete for block space and fees like any others, and no block has to carry them.

## Where a bond's value lives

The chain tracks three staking pools. The delegated pool holds the value of active bonds, the undelegated pool the value of unbonding bonds, and the finalizer rewards pool the finalizer rewards. A create moves value from a transaction into the delegated pool, an unbond moves it to the undelegated pool, and a withdraw moves it out of the undelegated pool into the transaction's balance. A burn moves the burned value out of the pool that held it into Zcash's NSM Value Balance, from which later block subsidies reissue it. [Rewards](./rewards.md) explains how value is added to the pools.

## Several actions in one block

Actions are judged in block order against the state the earlier transactions leave. A bond can be created and redelegated in one block, but not created and unbonded, since the delay has not passed. After an unbond or a withdraw, no action in the same block acts on the bond. No staking action is valid before staking begins, at a height that opens a staking day (see [Activation](../trailing-finality/activation.md)). And a reorganization that removes a block removes its actions and restores each bond to the state of the new chain.

## What is open

Whether a redelegate should be limited by the calendar, since a holder can move a bond between finalizers in every block, and whether consensus should enforce a minimum fee on a staking action, are open (see the Open issues of the ZIP).
