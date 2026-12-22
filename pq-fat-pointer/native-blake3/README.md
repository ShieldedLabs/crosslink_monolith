# Batched BLAKE3 compression proofs

This experimental Rust crate proves the first 256 output bits of BLAKE3
compression calls. The standalone prover supports 1 through 1,024 ordered
calls. Both prover and verifier take the public call table separately.
Its size is 144 bytes per call, in addition to the proof. For a recursive
guest, `batch_witness` supports up to 4,504 calls in one proof.

```rust
pub type Call = [u32; 36];
pub fn compress(input: &[u32; 28]) -> [u32; 8];
pub fn prove(calls: &[Call]) -> anyhow::Result<Vec<u8>>;
pub fn verify(calls: &[Call], proof: &[u8]) -> anyhow::Result<()>;
```

| Word indices | Meaning |
| --- | --- |
| 0–7 | Chaining value, the key for a single keyed block |
| 8–23 | Message block, already padded to 64 bytes |
| 24–25 | Counter, low then high |
| 26 | Block length in bytes |
| 27 | Flags |
| 28–35 | Claimed output |

All words use little-endian encoding. The circuit checks the raw compression
relation for the supplied words. A caller proving BLINCS must independently
enforce the key, message derivation, padding, lengths, flags and address
schedule. The surrounding protocol must authenticate the same calls in the
same order, including their count, and check signature and voting semantics.
This crate alone provides neither recursive aggregation nor privacy.

## Running locally

Run the standalone commands from this directory with its own lockfile. The
standalone packed-proof example and its guest use the original leanVM
transcript. The separate [BLINCS engine](../engine) patches WHIR and the
transcript to use BLAKE3. Running all standalone tests via
`cargo test -p native-blake3` inside the engine mixes the two protocols.
Four legacy round trips fail in that configuration. The engine uses the
compression reduction from this crate and supplies its own commitments.
[The parent checks](../verification/recursion/full/check.sh) run those
shared tests and the current end-to-end checks against the patched engine.

### Full flat batches

For exactly 574,464 active calls at memory tier zero, an x86-64 build with
AVX2 and GFNI stores the transposed witness, including the supplied carry
bits. The [projected reduction](src/sumcheck/projected.rs) computes the
late XOR differences before applying linear wiring. A tile of 64 calls
uses 11,904 words instead of two words per carry gate. Other shapes and
memory tiers retain their own storage strategies. [The Lean model](../verification/compact/storage/README.md) covers these four rounds. [Paired measurements](../measurements/2026-12-22-full-pair/MEMORY.md)
cover peak memory, timing and proof-byte agreement on Intel.

### Standalone crate

```sh
export RUSTFLAGS='-C target-cpu=native'
cargo test --release --locked
cargo run --release --locked -- 3
```

The binary generates 1,024 single-block keyed XOF calls with the Rust
`blake3` library. The argument sets the number of prove/verify repetitions.
The printed proof size excludes the public table. For a shorter batch the
prover repeats the last call until it fills the fixed shape. The original
length is bound into Fiat–Shamir. The tests include reference XOF calls
of 16, 32, 48 and 64 bytes, corruption of each of the 36 call words,
inconsistent carries, changed valid calls, reordering, truncation and
mutations of the proof and opening inputs.

## Standalone construction

Each row has 16,384 bits. Its 1,152 public bits precede 10,752 carry bits
and 4,480 zeros. The 336 two-input additions arise from six additions per
G function, eight G functions per round and seven rounds. Bit zero has
incoming carry zero. Over characteristic two, each bit constrains

```text
(x + carry_in) (y + carry_in) + carry_in + carry_out = 0
sum = x + y + carry_in
```

The first equation fixes the outgoing carry for Boolean inputs. The second
is a linear substitution. XOR and rotations also use linear substitutions.
Another 256 equations check the output bits. Concrete execution and
evaluation of the linear forms share the round schedule in `src/circuit.rs`.

1. Commit the 1,024 rows as 2^18 words in GF(2^64), packing the bits
   least significant first. The outer commitment digest covers the WHIR
   domain, shape, Merkle root and out-of-domain answer. The outer
   Fiat–Shamir transcript starts with the label `Crosslink BLAKE3 calls/1024 v1`
   and absorbs the statement hash and commitment digest. The statement hash
   is Keccak-256 of the little-endian u64 count followed by the unpadded
   list of calls in row order.
2. Combine the 11,008 residuals with successive powers of a fresh field
   challenge. The resulting polynomial F is quadratic in each call
   coordinate. For a fresh 10-coordinate point r, sumcheck tests that
   the sum of eq(r,t) F(t) over Boolean call indices t is zero. The current
   equality factor is implicit. Each round sends three coefficients of q,
   checks the previous claim against q₀ + rᵢ(q₁ + q₂), then evaluates q
   at a new challenge. Arithmetic uses GF(2^192).
3. At the final call point, the verifier folds the public bits locally,
   reads the folded carries and checks the final constraint evaluation.
   The transcript absorbs the carries before sampling 14 fresh coordinates
   for the bit axis. The verifier combines all columns, including the
   zero tail, into one claimed evaluation.
4. Open that evaluation at the 14 bit coordinates followed by the 10 call
   coordinates, least significant first. The ring switch checks the 64
   bit slices of the packed words. WHIR batches this claim with the
   out-of-domain claim. The verifier checks the outer seed, point and
   value against the echoes in the opening and requires exact consumption.

The proof starts with 32 bytes of commitment, 720 bytes of sumcheck
messages and 258,048 bytes of folded carries, followed by a variable-size
WHIR opening. Field elements use three little-endian u64 limbs.

## Recursive guest advice

`recursive_witness(calls, digest)` takes exactly 565 ordered calls, including
any padding supplied by the caller. It repeats the last call to reach 1,024.
The caller must bind the external 32-byte digest to the ordered calls. The
recursive verifier must also check their folded input and output bits.

The guest protocol uses a single leanVM transcript with IV
`[0x33424c43, 1, 0, 0]` and the external digest. It commits directly to the
WHIR root and out-of-domain answer before sumcheck. It transmits all 11,904
folded columns before sampling the 14 bit coordinates. The opening follows
directly with 64 bit slices. Checked native replay verifies sumcheck, the
folded public columns and WHIR before returning 12,062 scalars and three
groups of 223, 56 and 32 Merkle paths in upstream read order. These arrays
supply advice to the guest. The standalone proof format remains separate.

### Multi-signature guest advice

`batch_witness(calls, digest)` takes 563 calls per seat. Each seat has
561 signature slots and the shared tail holds two roster slots per seat. It
repeats the final call of the whole batch to fill the padded row count.
The IV is `[0x33424c43, 2, log2(rows), 0]`. The guest must bind the same
ordered calls to the external digest and check the folded input and output
bits, including the contribution of every repeated row.

| Signatures | Calls | Padded rows | Advice scalars | Merkle paths by level |
| ---: | ---: | ---: | ---: | --- |
| 1 | 563 | 1,024 | 12,062 | 223, 56, 32 |
| 2 | 1,126 | 2,048 | 12,083 | 223, 56, 32 |
| 4 | 2,252 | 4,096 | 12,064 | 223, 56, 32, 22 |
| 8 | 4,504 | 8,192 | 12,073 | 223, 56, 32, 22 |

The folded columns begin at zero-based scalar index `3 + 3 * log2(rows)`.
To bind them, encode each field as three little-endian u64 limbs and hash
each consecutive group of 64 fields with Keccak-256. Hash the concatenation
of the 186 digests with Keccak-256, preserving order. Absorb this final
digest as two 128-bit halves before sampling the 14 bit coordinates.
The returned advice supplies all 11,904 fields in place of the digest so
the guest can recompute it. The next 64 scalars are the bit slices.

Tests exercise all four shapes with synthetic compression calls and
independently replay this encoding from the returned guest advice.

## Assumptions and dependencies

The check relies on binding of the packed commitment and ring switch,
the binary field representation, collision resistance of Keccak-256 and
the Fiat–Shamir random oracle model. Packing fixes each committed word's
Boolean coordinates. Sampling after commitment prevents choosing the
witness in response to the constraint weights. Sampling the bit point
after absorbing the folded carries binds those claims and the locally
reconstructed public bits to the committed rows through a single random
multilinear evaluation. The folded carries are disclosed. This composition
has no independent audit or end-to-end security proof.

The field, transcript, polynomial commitment and WHIR code come from
[leanVM](https://github.com/leanEthereum/leanVM/tree/029b584a0d74aa62dd1868b7aabda2a5ed406f16).
The proof uses its rate 1/2 WHIR configuration and upstream query counts
and grinding settings. See [the verifier adapter](vendor/verifier/README.md)
for provenance of the seven unchanged upstream modules, the local entry
point and the [MIT](vendor/verifier/LICENSE-MIT) and
[Apache 2.0](vendor/verifier/LICENSE-APACHE) licenses.
