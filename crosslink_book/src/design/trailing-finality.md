# Trailing Finality

Trailing finality is how Crosslink gives Zcash finality. Finalizers decide a second chain, the BFT
chain, with [bounded Tendermint](./bounded-tendermint.md). Each block of the BFT chain, a trailing
finality certificate (TFC), finalizes one block of the proof-of-work chain, its snapshot, once that
block lies under a fixed number $\sigma$ of proof-of-work blocks. The finalization trails the tip of
the proof-of-work chain, hence the name.

The two chains refer to each other. A TFC carries the $\sigma$ proof-of-work headers above its
snapshot, so it commits to work that has already happened. A proof-of-work block names the newest
TFC it knows through a fat pointer its header commits to, so the work that follows a decision commits to
it. From the two chains each node derives a best chain and a local finality: the block it treats as
final, which it never rolls back and never abandons for a chain that excludes it.

Proof of work keeps ordering transactions and issuing the coin. The BFT chain only raises a floor
under the node's own choice, and only to blocks that its own chain has already buried. A stall of the
BFT chain does not stop blocks, rewards or transactions; it leaves local finality where it is. An
exchange, a merchant or a bridge can treat a transaction as irreversible on the word of a
supermajority of stake, and not on a confirmation depth chosen by guesswork.

## This chapter

Each page explains one part of the design and links the rules of the ZIP it describes,
[Crosslink: Trailing Finality](../zips/draft-shieldedlabs-crosslink-finality.md).

| Page | It explains | ZIP sections |
|---|---|---|
| [The Two Chains](trailing-finality/two-chains.md) | What each chain holds, what a TFC and a fat pointer are, and how validation crosses from one chain to the other. | [Trailing finality certificates](../zips/draft-shieldedlabs-crosslink-finality.md#trailing-finality-certificates), [Block format](../zips/draft-shieldedlabs-crosslink-finality.md#fat-pointer) |
| [Chain Rules](trailing-finality/chain-rules.md) | When a TFC and a block are valid, how proposers, finalizers and miners behave, why the rules give safety, and how finalizer keys rotate. | [Validity](../zips/draft-shieldedlabs-crosslink-finality.md#validity-of-trailing-finality-certificates), [Voting](../zips/draft-shieldedlabs-crosslink-finality.md#voting-on-trailing-finality-certificates), [Finalizer keys](../zips/draft-shieldedlabs-crosslink-finality.md#finalizer-keys-and-signatures) |
| [Fork Choice and Local Finality](trailing-finality/fork-choice.md) | How a node chooses its best chain and moves its local finality, with examples. | [Fork choice](../zips/draft-shieldedlabs-crosslink-finality.md#fork-choice) |
| [Finality and Ledger State](trailing-finality/finality-and-ledger-state.md) | What "final" means to a node, what wallets are told, and which ledger state consensus reads. | [Finality](../zips/draft-shieldedlabs-crosslink-finality.md#finality), [Wallets and light clients](../zips/draft-shieldedlabs-crosslink-finality.md#wallets-and-light-clients) |
| [Activation](trailing-finality/activation.md) | How the BFT chain begins from proof-of-work state alone. | [Activation stages](../zips/draft-shieldedlabs-crosslink-finality.md#activation-stages), [BFT genesis](../zips/draft-shieldedlabs-crosslink-finality.md#bft-genesis) |

The ZIP's [Model and assumptions](../zips/draft-shieldedlabs-crosslink-finality.md#model-and-assumptions),
[Security properties](../zips/draft-shieldedlabs-crosslink-finality.md#security-properties) and
[Security argument](../zips/draft-shieldedlabs-crosslink-finality.md#security-argument) say what
the design assumes and what it promises, and [Security Properties](../concepts/security-properties.md) says what users need from it.
The pages on [Bounded Tendermint](./bounded-tendermint.md), [Staking](./staking.md),
[Slash Forks](./slash-forks.md) and [Network Protocol](./network-protocol.md) cover the other
parts the rules here depend on.
