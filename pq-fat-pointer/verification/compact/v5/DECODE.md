# V5 public statement decoding

`Native::equations` reads the same 238-byte statement using
`engine/src/flat/v5/decode.rs`. That standalone Rust module has no external
dependencies, unsafe code or allocation. Its production bytes are the input
to Charon and Aeneas. The application still uses the existing vote, context
and statement types. The public encoding is unchanged.

| Byte offsets | Field | Interpretation |
| --- | --- | --- |
| 0–31 | Namespace | 32 bytes |
| 32–63 | TFC hash | 32 bytes |
| 64–71 | Height | Little-endian u64 |
| 72–75 | Flagged round | Little-endian u32 |
| 76–77 | Seat count | Little-endian u16 |
| 78–205 | Signer bitmap | 32 consecutive little-endian u32 words |
| 206–237 | Roster commitment | 32 bytes |

## Checked statements

* `ReaderDecode.statement_exact` quantifies over every representable input.
  Rust returns no fields exactly when the length differs from 238. For a
  successful result, all seven fields agree with the independent Lean
  decoder and reconstruct the input without omitted or extra bytes.
* `ReaderDecode.every_statement` shows that every list of 238 bytes can be
  supplied as an Aeneas slice and decoded successfully. The proof uses the
  inverse of the existing `FlatSpec.statementWire` equivalence.
* `ReaderDecode.statement_encoded` is the composition theorem for callers
  that already know the bytes encode a particular statement.
* `ReaderDecode.from_le` connects the bit-vector conversion to the independent
  little-endian interpretation. `ReaderDecode.bitmap_selected` proves that
  each of the 1,024 native word bits agrees with `FlatSpec.Statement.selected`.

## Scope and reproduction

Parsing admits every correctly sized string, including those with zero
height, an unset precommit flag, invalid seat counts or bits outside the
roster. The existing application checks remain in the caller. No conclusion
about vote validity, quorum or cryptographic acceptance follows from parsing.

The typed field mapping in `v5.rs` is outside the extracted unit. Its
differential tests use the existing bincode decoder as an independent oracle
and verify re-encoding. This evidence is separate from the Lean theorems.
The same Charon, Aeneas, compiler, target and runtime assumptions as the
other v5 controller proofs apply.

From `pq-fat-pointer`, with the pinned local tools and v5 dependencies
available, run the normal controller extraction and focused Rust tests.

```bash
scratch=$(mktemp -d)
python3 -B verification/compact/v5/controllers.py "$scratch/controllers"
cargo test --offline --locked --manifest-path engine/Cargo.toml --lib flat::v5::decode
```

[TypedStatement.lean](TypedStatement.lean) constructs a mathematical
statement directly from the decoded fields. Its projection agrees with
the independent statement decoder on all inputs and selects the same
bitmap bits. The integrated stock-kernel audit includes the Rust
extraction, the field proofs and this projection. Review the Rust
struct literal in `decode_statement` separately.
