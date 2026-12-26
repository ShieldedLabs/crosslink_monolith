# Full verification of two flat certificates

A relay receives two flat v5 certificates and their ordered public
statements. A recipient checks one parent against those same statements
and the expected configuration. Each child must pass its own strict quorum.
The parent conveys neither child packet to the recipient.

## What the circuit must enforce

For each child, bind the exact statement to the roster, signer selection,
hints and proof suffix. Enforce standalone framing, transcript and equations,
including authentication of sampled rows and exact input consumption. The
parent binds the two checks in order and verifies its own final opening.

## Reusable verifier relation

[FullPair.lean](FullPair.lean) defines `Child`, `Relation` and `Claim`.
Review `claim_iff` for the equivalence with normalized private witnesses and
`translated` for the conditional correspondence of the extracted relay
reference. The [named-roster audit](named-roster/README.md) gives the current
standalone verifier correspondence and its execution assumptions.

## Proof transport

[TapeCursor.lean](TapeCursor.lean) relates the single unread window to the
reference split cursor under the trace's front-budget premise. The
[transcript audit](NONCE.md) locates the proofs for truncation, ordered reads
and the use of the original suffix in both native passes.

## Native observation records

The [storage diagnostic](cases/storage.sh) compares complete observation
records from both native passes and an independent Lean reader. The
[expected records](cases/storage.sha256) are test evidence.

## Recipient checks

[FullParent.lean](FullParent.lean) relates the portable parent frame and
caller policies to the reference envelope. Review `translated_for` and
`pinned_children` for the ordered statements and per-child bitmap policies.
The theorem assumes the body verification contract. The
[full-parent review](../../recursion/full/REVIEW.md) tracks correspondence
of that body to the circuit.
