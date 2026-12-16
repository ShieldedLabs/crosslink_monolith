<a id="part-iv"></a>

# PART IV — STAKE

<a id="section-11"></a>

## 11. FINALIZERS AND ROSTERS

Participants in the BFT layer are finalizers. A finalizer's voting power is the stake delegated to it (section 12). Every "percentage of finalizers" here is stake-weighted, never a headcount.

### Active and inactive rosters

Finalizers are split into an active roster and an inactive roster. The roster for a given certificate must be a pure function of finalized PoW state plus the slashing config (section 16). The active roster is selected as the top N finalizers when sorted by voting power, where N is the active roster length (a fixed constant).

<details>
<summary><strong>Rationale</strong>: why two rosters</summary>

The split exists for performance and technical reasons — it bounds the number of parties per BFT round — and is not a reward or penalty mechanism.

</details>

### Finalizers opt in

A finalizer publishes an address that acts as a capability carrying its own signature consenting to act as a finalizer. Delegation requires this consent.

### Who is behind a finalizer

Crosslink has no internal web of trust.

<details>
<summary><strong>Other details</strong>: off-protocol attestation, and a possible signed-message channel</summary>

The expectation is that Zcash organisations will attest outside the protocol that a finalizer is run by a particular provider or company, and that users can combine several attestations into a reasonable judgement.

A possible built-in feature: since finalizers already have keys, they could sign short, namespaced messages that nodes gossip at a rate limit of about one per active finalizer — "down for maintenance Tuesday; planned, not malice." Today such notices go out on forums or social media, unlinked to the on-chain identity. The most important use would be during a slash fork, where finalizers need to signal which side they will be on. [Idea only.]

</details>

### Uniformity, and no automatic slashing

There is no automatic slashing, and all active finalizers are paid together on every block, by stake. Punishment is a social process (section 16).

<details>
<summary><strong>Rationale</strong>: why uniform, and why no automatic slashing</summary>

Because peers do not agree on exact vote sets (section 6), the protocol cannot reward or punish individual votes.

</details>
