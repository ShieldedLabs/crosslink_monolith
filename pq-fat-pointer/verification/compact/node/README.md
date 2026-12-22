# Zebra context adapter

Call `Expected::from_block(block, VotingAt { height, voting }, lookup)` with a validated Zebra block. The citation is in the block body. A header alone cannot supply it. Use `from_pointer` when Zebra has already supplied its authenticated citation. The caller gets the height-specific `VotingRoster` from trusted state. The proof system treats chain selection as authoritative. A PoW height or the current tip does not identify this snapshot.

| Field | Source |
| --- | --- |
| TFC hash, BFT height and flagged precommit round | The exact 44 bytes of `block.fat_pointer_to_tfc.vote_for_block_without_finalizer_public_key` |
| Namespace | `voting.vote_namespace` |
| Length and ordered weights | `voting.roster`, one 64-bit stake per member |
| BLINCS keys | An authoritative lookup by the member’s 32-byte `PubKeyID`. Supply each 48-byte key in full. There is no built-in production registry yet. |
| Commitment | Compute from the ordered BLINCS keys and stakes. The certificate’s `r` and `r_b` are signature roots. |
| Signer set | Use the committed signer IDs or the certificate’s 16-bit mask. Reject unsupported formats. For an independent vote request without a committed mask, use `for_vote` and verify the exact submitted bitmap. |

A legacy hash certificate supports at most 16 seats. The independent v5 public statement supports 1,024. The adapter never expands a certificate to cover a larger roster or substitutes regtest key derivation, the Epoch padding convention or another snapshot. It requires strict quorum mode. It assumes Zebra already validated the block and its citation. It does not convert a v5 proof into evidence of the signature roots in an Epoch or Nova envelope.

`inputs()` returns the trusted template and bitmap policy. Pass both, plus the exact received bytes, to `flat::v5::verify_for` or use `expected.verify::<flat::v5::Native>(statement, proof)` when both crates are linked. `bind` is a context comparison only.

The [fixture](tests/bytes.tsv) uses synthetic public values and Zebra’s own serialization, commitment writer and vote identity. [Rust](tests/chain.rs) and [Lean](Fixture.lean) check the same bytes, including nonzero stake bytes above bit 31. No test key or fabricated block is a live chain observation. Run `cargo +1.94.0 test --locked --offline` from this directory. The [v5 check](../v5/check.sh) also runs the Lean side on the stock build.
