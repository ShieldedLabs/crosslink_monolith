# Security

Crosslink's security rests on what its two parts, proof of work and the BFT protocol, are assumed to provide, and on the rules that combine them so that a failure of one does not become a failure of both.

- [Security Properties](../introduction/security-properties.md) says what Crosslink must achieve for its users: irreversible finality, liveness and availability, finality progress, censorship resistance and supply integrity.
- The [Security argument](../zips/draft-shieldedlabs-crosslink-finality.md#security-argument) of the Trailing Finality ZIP holds the safety and liveness goals, the [assumptions](../zips/draft-shieldedlabs-crosslink-finality.md#model-and-assumptions) on proof of work and on the BFT protocol that they rest on, and the argument that the goals follow.

The two pages below look at the design from further out.

- [Consensus Verifiability](consensus-verifiability.md) says what it means for a property to be verifiable by any node, and what that demands of the protocol.
- [The Five Component Model](five-component-model.md) assigns each attack to the component that prevents it, and asks what survives when an attacker controls some share of each.
