# Crosslink Design

Crosslink adds a second chain to Zcash. Its blocks, trailing finality certificates (TFCs), are decided by finalizers running bounded Tendermint, and each one finalizes a block of the proof-of-work chain once that block is buried under a fixed number of proof-of-work blocks. Zcash's proof-of-work consensus keeps choosing the chain, producing blocks and carrying transactions. This chapter gives the shape of the design; the [ZIP drafts](../zips.md) specify it and the [glossary](../glossary.md) defines its terms.

## The two chains

- The proof-of-work chain is Zcash's, with a fat pointer added to each block header. The fat pointer names a TFC and carries the finalizer signatures that decided it. All ledger state, including bonds and rosters, lives on this chain.
- The BFT chain is a sequence of TFCs, one per BFT height. A TFC names its parent TFC, carries exactly $\sigma$ proof-of-work headers, and finalizes the parent of the first of them, its snapshot.

Each chain refers to the other. [Trailing Finality](../zips/draft-shieldedlabs-crosslink-finality.md#overview) specifies the pair, when a TFC is valid and when a proof-of-work block is valid.

## Finality

A node holds a best proof-of-work chain, chosen by work among the chains that contain its local finality, and a local finality that only moves forward along that chain. A decision of the BFT chain moves local finality only when a block on the node's best chain cites the decision and the snapshot is buried at least $\sigma$ deep on that chain. A stall of the BFT chain does not stop proof-of-work blocks, rewards or transactions; it stops local finality from advancing. See [Fork choice](../zips/draft-shieldedlabs-crosslink-finality.md#fork-choice) and [Local finality](../zips/draft-shieldedlabs-crosslink-finality.md#local-finality), and the [visual guide](../guides/finality-and-fork-choice.md).

## Finalizers and stake

Finalizers vote with the stake delegated to them in bonds on the proof-of-work chain. Each BFT height has a voting roster, the largest finalizers by stake, and a quorum is more than two thirds of its voting power. See [Staking](../zips/draft-shieldedlabs-crosslink-staking.md) and [Bounded Tendermint](../zips/draft-shieldedlabs-crosslink-bounded-tendermint.md).

## Accountability

The protocol does not slash automatically. If finalizers misbehave, users adopt a slash fork by configuring their nodes, which terminates the named finalizers and burns the bonds delegated to them. See [Slash Forks](../zips/draft-shieldedlabs-crosslink-slash-forks.md), and [User-Led Emergency Hardforks](../concepts/user-led-emergency-hardforks.md) for the reasoning.

## _WARNINGS_

- The security argument for Crosslink, safety and liveness under stated assumptions, is not yet written; see [Security argument](../zips/draft-shieldedlabs-crosslink-finality.md#security-argument).
- TODO: Verify the security properties of bounded Tendermint on their own.
- TODO: Vet every trade-off decision for market fit, while keeping a minimum high bar for safety befitting Zcash's pedigree.

## Design Decision Records

During prototyping of `zebra-crosslink` we documented many design decisions as [Architecture Decision Records](https://adr.github.io/) (ADRs), inspired by their use in upstream `zebra`. These are especially important for our Prototype-then-Productionize approach, since they record key decisions we should review for production readiness.

Those early records are very rough and tracked on this [zebra-crosslink ADR Google Sheet](https://docs.google.com/spreadsheets/d/1X6dMxrkbWshhy8JwR7WkNC7JuN1J5YKNFzTcR-BolRo/edit?gid=0#gid=0). During productionization we are incorporating their substance, including rationales and alternatives considered, into this book, whether or not we keep the ADR format itself.
