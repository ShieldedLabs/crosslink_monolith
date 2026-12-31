# Compact v5 candidate

**[Full 2-to-1 recursion](FULL.md)** is the active goal. The v5 merge described below carries public child reductions.

The [Rust prover](../../../engine/src/flat/v5.rs) and [one-layer merge](../../../engine/src/flat/recursion/v5.rs) are used by the node, in its process `zebrad certificate-proofs`.

## Public inputs

The caller independently selects v5, suite 1, profile 1 and rate 1. It must obtain the vote and roster from trusted context. The 238-byte public statement is the namespace (32), TFC hash (32), positive BFT height (8), flagged precommit round (4), roster length (2), exact signer bitmap (128) and roster root (32). All integers use little endian. The block may additionally pin the bitmap.

The flat header contains `43 46 50 05 01 01 00 00` and an exact 4-byte payload length. The marker changes the transcript initialization. The payload contains each 48-byte key, 8-byte positive stake and 32-byte finalizer name in order, then 80 hint bytes per selected signer, then the proof. Count every stake in the denominator. The sum is below 2^74 and the scaled products below 2^76. Rust uses u128. Accept strict quorum only. The complete flat file must fit 1 MiB.

The merge header is `CLB3MR05` followed by four bytes for suite, profile, rate and arity. Each of the 2–8 child records contains a little-endian 4-byte reduction length, the complete reduction including explicit roster, and 24 bytes per nonfinal projection. The child’s standalone 12-byte header is checked at generation. Its version and parameters are fixed by the merge profile. The merge transcript binds the ordered statements, their lengths, the records and the header. Every occurrence has its own full roster. No reference flag is decoded. The parent body consumes the remaining bytes.

Reserve 519,552 bytes for unshared child paths and 12 for the flat header. This leaves at most 529,012 bytes per reduction and at most five projections. The envelope limit is 5,281,676 bytes including a separate 1 MiB parent body. The [earlier path estimate](../../recursion/RecCapacity.lean) assumes the specified schedule. Connecting every native schedule and all honest outputs to these bounds remains an obligation. The v5 format changes none of the 17-bit grinding checks.

## Evidence and boundaries

The [named-roster audit](named-roster/README.md) gives the current flat verifier
coverage and its execution assumptions. See the [transcript reviewer’s guide](NONCE.md)
for the native reader and the [full-parent relation](FULL.md) for recursion.
The [earlier 56-byte roster checkpoint](CORRESPONDENCE.md) records its own scope.

## Reproduction

Run [check.sh](check.sh) with the pinned Linux extraction tools and Lean
dependencies. Use a new absolute output path.

```bash
bash check.sh /absolute/new-output
```

The replay compares the [expected decisions](cases/mixed.tsv) and [native storage
records](cases/storage.sha256) with the independent verifier. The
[named-roster audit](named-roster/README.md#replay) has the release replay.
