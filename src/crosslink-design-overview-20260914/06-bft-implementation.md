<a id="section-6"></a>

## 6. THE BFT IMPLEMENTATION

The BFT layer is Tendermint-derived, with the ternary validity state (section 5) encoded in the protocol itself.

<details>
<summary><strong>Implementation detail</strong>: Tenderlink</summary>

The BFT layer (Tenderlink) is a reimplementation of Tendermint. Reuse was not possible because the ternary validity state must be encoded in the protocol itself.

</details>

One property shapes the whole economic design: peers reach consensus on the decision for a certificate (was it approved by two thirds of stake-weighted power?), but different peers may hold different subsets of the votes that made up that two thirds. The outcome is agreed; the exact signature set is not. The protocol therefore cannot use "who voted for what" as evidence for anything — not slashing, not per-vote payouts. See sections 11 and 16.

A second assumption of Tendermint matters for slashing: every finalizer must have an identical understanding of who is in the roster. Section 16 spells out what that forbids.
