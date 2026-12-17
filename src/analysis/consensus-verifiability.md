# Consensus and Verifiability

A consensus protocol of the kind Zcash uses lets anyone verify, without asking permission, that a state update was included in a global consensus, and lets anyone construct updates and try to get them included. This page states what that requires of the protocol, and what it means for a property to be verifiable.

## Consensus and group decisions

In this book "consensus" is the technical term for agreement reached by a protocol. When people arrive at a decision by any process, this book calls it a group decision: "when the community decides to change the protocol", not "when there is consensus on a change". The [slash fork](../design/slash-forks.md) is the clearest example of the difference: the protocol runs no vote on it, and the group decision happens among users, outside the protocol.

## What the protocol class requires

Two properties of the definition above constrain the protocols of interest, Crosslink among them.

**Anyone can take part.** The protocol must be fully and publicly specified, so that anyone can interact with it using technology of their own choosing. This is why the [specification](../zips.md) is complete enough for an independent implementation.

**No permission, and no authority.** A permissionless protocol cannot depend on any social authority or identification, since a participant that no authority knows of, or that an authority excludes, must still be able to take part. The protocol can rely only on the results of message passing between peers that it cannot tell apart. In technical terms, an authority that prevents participation is indistinguishable from a denial-of-service attacker, and this simplification is a large part of why protocols of this class can have strong security properties.

Joining the network raises an introduction problem: how new software finds its first peers. How people learn about the network and choose software is a social question outside this design. At the protocol level, node software ships with a set of introductory peers chosen from varied reliable participants, and independent implementations give some resilience against exclusion. See [Peer addresses and discovery](../zips/draft-shieldedlabs-crosslink-networking.md#peer-addresses-and-discovery).

## Objective verifiability

Verifying nodes decide whether a ledger history is valid under the consensus rules. For any two nodes to reach the same decision, the decision must be objectively verifiable:

> An **objectively verifiable** property of a ledger history can be computed using only that ledger history as input.

Balances, when transfers happened, which authorization a transfer satisfied, the total supply, the supply of each shielded pool, and how changes to balances were bundled into transactions are all objectively verifiable. So is the top-level property that a history is consensus-valid. A node that relies only on the history, and on no information of its own, computes what every other node computes from that history, and by excluding every history that is not objectively verifiable as valid, it protects its users from many kinds of malice and accident.

Crosslink's finality is built to keep this property: whether a block is final under a [trailing finality certificate](../zips/draft-shieldedlabs-crosslink-finality.md) is determined by the block history alone, with no outside information. What a node itself treats as final depends on its own best chain, so the book calls it [local finality](../design/trailing-finality/fork-choice.md), and [finality and ledger state](../design/trailing-finality/finality-and-ledger-state.md) describes what that means for the state a node reports.

TODO: Write the account of how a node relies on a conclusion that another party computed, including succinct proofs of integrity, and of what is intersubjective between nodes and what is objective.
