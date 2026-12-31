# Rewards

Every block pays the staking reward, so staking feels like mining: put money in and earn. This page explains how a block's subsidy is split, who receives each part, and how every node comes to the same value for every bond. The rules are in the [Rewards](../../zips/draft-shieldedlabs-crosslink-staking.md#rewards) section of the Staking ZIP.

## The ZEC supply policy

Crosslink does not change how much ZEC is issued or when. The maximum supply, the issuance schedule that halves about every four years, and the funding streams are Zcash's, and every unit of ZEC stays accounted for by the consensus protocol. Crosslink only changes who receives the part of each block's subsidy that is left after the funding streams. Transaction fees are not part of that subsidy and are not shared: they go to the miner as before.

## The split

Call the part of the block subsidy that is left after the funding streams the remaining subsidy. Every block divides it three ways:

- 50% to the miner, through the coinbase transaction as before.
- 45% to bonds, in proportion to their value.
- 5% to finalizers as commission, in proportion to their stake.

Staking is rewarded for the mechanism as a whole, never for particular finalizer or miner behaviour. The staking share is paid whatever the state of finality: no vote, certificate or finality gap enters it. The coinbase transaction deposits the staking share, so no miner can claim it. Destruction of funds is reserved for a slash fork, which users start when they judge that a staker aided or was negligent in an attack.

A miner gets no separate reward for including a new trailing finality certificate (TFC). Its share is the same whether its block names a newly decided TFC or the one its parent names.

<details>
<summary>Alternatives and questions: paying miners for certificates</summary>

- **Why not pay the first block that names a new TFC?** That block would be worth more than its neighbours, which gives other miners a reason to replace it instead of building on it. The payment would also have to come out of someone else's share.
- **Why not require every block to name the newest TFC?** Nodes cannot agree on when a miner first saw a decision, so they could not agree on which blocks broke the rule. Naming the parent's TFC is therefore always valid.
- **Then why would a miner include one?** It costs next to nothing, honest miners do it by default, and finality makes the coins a miner earns more useful. As an incentive this is weak.
- **What if some miners leave them out?** One block that names the newest TFC is enough, because every block after it must name one at least as late. Only miners who dominate the best chain can hold finality back (see [The finality gap](../trailing-finality/finality-and-ledger-state.md#the-finality-gap)).

</details>

Rewards come from a fixed share of each block's subsidy and are divided among whatever stake exists, so there is no guaranteed yield: the more stake, the less each bond earns. The two halving splits round in favour of the larger part, the miner and the bond pool.

## Bonds always earn

Every active bond earns from the bond pool in every block, whether or not its finalizer is in a roster. Backing an up-and-coming finalizer therefore costs a holder nothing, which works against centralization: large finalizers cannot hold delegators by threatening them with lower yield. A bond earns from the block that creates it, and not after the block that unbonds it, so waiting a block for a better share gains nothing.

## Finalizer commission and finalizer rewards

The 5% goes to the finalizers in the rewards roster, in proportion to their stake, and is credited to each one's finalizer rewards, a balance on the ledger. Finalizers need no transaction to be paid, and a staking action can convert them into a bond when the finalizer decides to. Finalizer rewards also earn from the bond pool, as a virtual bond delegated to their finalizer, so commission left there does not fall behind. Only those of finalizers in the rewards roster earn from the bond pool, which keeps the number of earners in a block independent of how many finalizers have ever received commission.

Commission is divided by the stake of the rewards roster alone. A holder who delegates to a finalizer outside the roster therefore does not shrink the commission of those who run the network, and splitting a stake over many finalizers changes nothing, so there is nothing to gain from running more identities. A finalizer that holds its own bonds earns commission on its whole stake and the bond yield on its bonds. That edge over a pure delegator is the margin that pays for running a finalizer.

A finalizer whose stake is not among the largest earns no commission. This makes the rewards roster a contest for places, and a bond that moves from an absent finalizer to a working one raises the working finalizer's rank at no cost to the bond.

## Every node must agree to the zatoshi

A bond's value decides voting power, and voting power decides which certificates are valid, so every node has to agree on every bond's value at every block. The arithmetic is therefore part of the protocol, and determinism beats precision. Every active bond, and the finalizer rewards of every finalizer in the rewards roster, holds shares of one pool. A block's bond pool is one addition to the pool's total, so every holder gains in proportion to its worth, and a value is that worth rounded down once, when it is read.

Within a block, the order is fixed. Any burn from a slash fork comes first, then the block's staking actions in order, then the rewards: the rewards roster from the state the actions leave, then the bond pool, then the commission, weighted by the roster members' shares. A bond created in the block takes part, and a bond unbonded in it does not.

### An example

Take a remaining subsidy of 1,000,000,001 zatoshi and a roster size of 2. The staking share is 500,000,000, the miner takes 500,000,001, and the staking share splits into 50,000,000 of commission and 450,000,000 for bonds. Two bonds of 100 ZEC each target X, whose finalizer rewards are 3 ZEC. Two bonds of 10 ZEC target Y and Z. X and Z are in the rewards roster, Y is not. The bond pool divides in proportion to value across all bonds and the finalizer rewards of X, so Y's bond earns although Y is outside the roster. The commission divides between X and Z in proportion to stake, and both amounts go to their finalizer rewards. The [share pool](../../zips/draft-shieldedlabs-crosslink-staking.md#share-pool) in the ZIP gives the arithmetic.

## Accounting

Every zatoshi of the staking share is either credited to a bond or to finalizer rewards, or added to the NSM Value Balance, which reissues it through later block subsidies. If a block has no active bond and no finalizer rewards in the rewards roster, there is nobody to receive the bond pool, and likewise for the commission when the rewards roster holds nothing. That part, and the fractions of a zatoshi that the share pool rounds away, go to the NSM Value Balance, never to the miner.

Each block sets the pools from the share pool. The delegated pool is what the active bonds' shares are worth, the undelegated pool the value of the unbonding bonds, and the finalizer rewards pool the rest of the share pool with the finalizer rewards held outside it, each rounded down, so each covers what its holders can read. A block that would leave the pools holding more than came into them is invalid, so no block creates value. Value moves between a shielded pool and a staking pool only through a create or a withdrawal. After a reorganization every bond, finalizer rewards balance and pool has the value that the new chain gives at each height.

## What is open

The ZIP specifies how the coinbase deposits the staking share as changes to the Zcash Protocol Specification, and that specification is still to be written. Mainnet values of the staking calendar and the roster size are open. The ZIP's Open issues list the rest.
