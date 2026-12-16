<a id="section-5"></a>

## 5. MUTUAL REFERENCE AND ITS CONSEQUENCES

Because each chain references the other, there is a serial dependency in both directions:

### PoW depends on BFT

A PoW block pointing at a certificate the node has not seen cannot be validated until the certificate arrives.

A node resolves a PoW block's `context_bft` only against its own store of decided TFCs, and a pointer that does not resolve defers the block. A decided TFC is final, so every context a node accepts is final. `LF(H)`, the last TFC final in the context of `H`, is therefore the TFC that `H.context_bft` points at, and no function of the BFT chain is needed to find it.
### BFT depends on PoW

A finalizer cannot vote on a proposal until it holds the proposal's snapshot and that block's ancestry (section 4).

### Order of validation

Validation across the two chains is interdependent but well-founded. Validating the TFC at BFT height h needs the roster read from the bonds at the snapshot of the TFC at h - 1 (section 10), and the PoW chain up to its own snapshot. Validating those PoW blocks needs the TFCs their fat pointers cite, all of which were decided before them. Processing decisions in BFT height order, each after the PoW blocks up to its snapshot, satisfies every dependency.

### The third validity state

Conventionally a proposal or block is valid or invalid. Crosslink adds "not yet determinable" on both sides: the node is waiting for data before it can take a position. That data may never arrive — a malicious peer can reference a hash for which nothing exists — so "pending" must be a state that can expire or be abandoned, never one the node blocks on indefinitely. [TBC: the exact rule.]

<details>
<summary><strong>Rationale</strong>: threat model</summary>

Robustness to malicious peers — dangling references, withheld data, attempts to wedge validation — is a standing constraint. Hash-only pointers, the third state, and tolerance for data that never arrives all follow from it.

</details>
