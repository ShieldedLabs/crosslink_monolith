# Security Properties

Crosslink is designed to provide five properties, and each is named for the attack that violates it. This page says what each property means for users. The [Analysis](../analysis.md) part examines how well the design provides them. The protocol-level statements of finality's own properties, Assured Finality and local finalization linearity, are in the [Trailing Finality](../zips/draft-shieldedlabs-crosslink-finality.md#security-properties) ZIP.

## Irreversible finality

Transactions enter a finalized state, and finalized transactions cannot be rolled back. Violating this property is a rollback attack.

All participants who are sufficiently in sync agree on a transaction's finality status, and if the protocol fails to provide finality, they agree that it failed. Proof of work offers nothing like this. Its finality is probabilistic, so each participant picks the rollback threshold at which they consider the protocol to have failed, and a rollback splits users into groups with competing interests. Crosslink's finality is the same for every node: local finality moves only forward, and a node never follows a chain that excludes it.

See [Finality and Ledger State](../design/trailing-finality/finality-and-ledger-state.md) for the kinds of finality Crosslink provides and [Fork Choice and Local Finality](../design/trailing-finality/fork-choice.md) for how nodes enforce it.

## Liveness and availability

Any user can get at least some of their transactions, paying a sufficiently high fee, into one of the next few blocks. Violating this property is a denial-of-service attack on blockspace. It has two forms: an attacker with enough mining capacity excludes every transaction but their own, or an attacker pays higher fees than any legitimate user on so many transactions that no one else gets in.

## Finality progress

Blocks become final, or they are removed from the chain, within a finite time. Violating this property is a finality stall attack.

A finality stall differs from a liveness failure: finality can stall while blocks full of new transactions keep arriving. The longer a stall lasts, the further apart the expectations and behavior of users who need finality and users who do not will drift, which is a growing economic and governance risk. Stalls are therefore especially damaging, and a stall of the BFT chain is the failure that the [slash fork](../design/slash-forks.md) exists to remedy.

## Censorship resistance

New transactions get processed even when an adversary tries to prevent those specific transactions. Violating this property is a censorship attack. It differs from a blockspace denial of service because the adversary targets: more general denial of service uses different techniques from targeted censorship.

An adversary can apply a censorship policy based on on-chain behavior and on metadata correlated from many domains. Because censorship and other privacy attacks draw on so many data sources, protecting against them takes techniques that lie outside Crosslink. In particular, Crosslink assumes that wallets, and potentially other infrastructure, protect their network privacy with defensive technology such as mixnets.

A stall is noticed at once, and a wide set of users can agree that it is happening. Censorship goes unnoticed except by its victims, and it can be hard to win wide recognition that it happened.

## Supply integrity

The total supply of ZEC is correct, and any user can verify that it is. Violating this property is a counterfeiting attack. [Rewards](../design/staking/rewards.md) explains how Crosslink's issuance preserves the supply.
