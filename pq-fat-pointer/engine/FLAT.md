# One non-recursive BLINCS-128 quorum proof

The `flat` backend takes up to 1,024 original BLAKE3 signatures on one
vote. It produces one proof with one WHIR commitment and opening. The
specialized circuit uses leanVM's binary fields, ring switch and WHIR
with a [standard BLAKE3 transcript and commitments](BLAKE3.md). It skips the general zkDSL CPU
execution trace. The original VM and recursive guests remain separate.

The [full-size measurements](BLAKE3.md) cover two distinct
1,024-signature precommits and the [merge of their proofs](MERGE.md).

## Reproduce

Run from `pq-fat-pointer/engine`. The example uses deterministic public
test keys. Fixture generation and compilation are outside the timers.

```sh
./setup.sh
cargo build --release --locked
cargo test --release --locked
target/release/crosslink-engine flat verify ../lean/tests/vectors/packed-1024.public tests/vectors/flat-1024.proof
cargo run --release --manifest-path ../statement/Cargo.toml --example fixture -- 1024 /tmp/pq-1024.batch /tmp/pq-1024.public
target/release/crosslink-engine flat prove /tmp/pq-1024.batch /tmp/result.proof
target/release/crosslink-engine flat verify /tmp/pq-1024.public /tmp/result.proof
./bench-flat.sh /tmp/pq-1024.batch /tmp/pq-1024.public 5
```

The benchmark script uses Bash, GNU time and an 8 GiB address-space limit
on Linux. Each pass launches a fresh prover and a separate verifier and
compares the result with the first proof. Use the upstream allocator
configuration and the default Rayon thread count. For quick tests, use
8 or 16 in the fixture command and separate file names.

The default child WHIR profile is 1. See [RATES.md](RATES.md) for other
profiles and the memory tradeoff. [Formal results](../formal/SECURITY.md)
cover admission, wiring, the interactive link check and its assumptions.
The verifier rejects duplicate wiring destinations using a per-row bitmask.

### Prove several votes in one process

For a stream of independent votes, create a `flat::Workspace::default()`
and call `flat::prove_with(batch, rate, Some(&mut workspace))` for
each batch. Use `flat::prove_at` for a single proof. The CLI can
process a list of batches in order.
For example, given two batches and unused output paths, run

```sh
target/release/crosslink-engine flat prove-many a.batch a.proof b.batch b.proof
```

Each job reads its own batch, starts a fresh transcript, checks the
result and writes one proof. A failed job stops the list. Earlier
proofs stay on disk. This command requires new output files so one
job cannot overwrite a later input. Use the optional `--log-inv-rate`
before `flat` to select a common profile for all jobs. To combine
separate proofs, use [merge](MERGE.md).

The workspace retains the BLAKE3 buffer for traces of at least 256
planes. The prover uses the same allocation in order for packed gate
pairs, dense field rows and the grouped wiring table. Each stage
initializes every entry it reads. A change in plane count releases the previous
allocation before building the new commitment. Drop the workspace to
release its buffer. This does not securely erase witness data. The
worker pools and jemalloc cache also survive between jobs, so memory
usage can stay near the process peak. Every job recomputes the
witness, challenges, commitment and proof.

## What the verifier checks

1. The caller supplies the expected vote, seat count, ordered roster
   commitment and 1,024-bit signer bitmap. The [parser](src/flat/mod.rs)
   consumes a fixed-length prefix derived from the count and bitmap.
   Each seat contributes its 48-byte public key and little-endian u32
   stake. The verifier reconstructs the BLAKE3 roster, rejects duplicate
   keys, zero stake and out-of-range bits, and checks
   `3 * signed > 2 * total` with u64 arithmetic. Each selected position
   contributes exactly once, in roster order.
2. The prefix then contains 80 bytes per selected seat, the 32-byte
   message digest and three 16-byte WOTS messages. The protocol label
   including the verifier-selected rate and the domain-separated BLAKE3
   hash of the serialized statement followed by this prefix seed the
   transcript. The verifier derives the path indices
   and WOTS digits from the disclosed values. Each value is also
   constrained to equal the corresponding BLAKE3 output.
3. The prover commits one packed trace covering 561 calls per selected
   seat, including vote binding. It records the calls without generating
   guest lookup indices. The [witness generator](../native-blake3/src/circuit.rs)
   evaluates eight compressions together, checks all eight output words
   per call and writes complete groups into three strips. Each row
   contains 18 I/O words and 168 carry words of 64 bits. Six more words
   complete the third 64-word strip. These six words and all padding
   rows are zero, including unused lanes of a partial group. Groups of
   rows form aligned blocks within each strip. For 1,024 signers the
   574,464 calls occupy nine blocks of 65,536 rows in each strip. The
   prover commits 113,246,208 words. It takes the out-of-domain sample
   immediately after the commitment.
4. The [call sumcheck](../native-blake3/src/sumcheck.rs) checks the
   carry and output equations. The IV uses the multilinear extension
   of the active-row indicator so padding rows can be zero. In the
   first two rounds, the circuit builds histograms as it emits bit
   planes for groups of 64 calls. One five-bit key per four calls
   describes two adjacent products, two diagonals and their mixed
   product. Collapsing the histogram one bit at a time gives all
   five weighted sums. Rounds three and four share a scan over each
   group of 16 calls. Both use a 128-entry product table. Pairs with
   a zero factor map to index zero. The other pairs use 120 slots,
   since swapping two factors preserves their product.
   For each pair of rounds, the second interpolation waits until the
   transcript binds the first round's message and samples its challenge.
   Rounds five and six multiply four gate weights at a time by the left
   input. For each byte position in the right input, the prover groups
   those products by byte value, then takes a 256-entry table dot
   product. [Grouping by byte](../formal/Buckets.lean) gives the same
   result as multiplying both inputs at every gate. For differences
   of 64 and 128 calls, x86-64 builds with AVX2 and GFNI transpose
   64 gates at a time into little-endian byte columns. Two `BitFold`
   evaluations recover the left and right inputs. The prover combines
   four products at a time. Other builds and incomplete tiles use
   direct table lookups.
   The prover splits the selector after at most ten coordinates. Each
   worker sums a tile against the same low-coordinate weights, then
   multiplies the partial sums by the weight of that tile. This gives
   the same three round coefficients by [distributivity](../formal/Buckets.lean).
   After eight rounds, leanVM's `BitFold` folds each group of 256 calls
   into a field row. At 256 or more packed planes, the prover overwrites
   the packed buffer with these rows. Smaller traces use separate
   worker allocations. Each row includes a coordinate for the active-row
   indicator, including the final partial group. Each worker builds one
   adjacent pair and immediately evaluates its gate products. Once the
   transcript supplies a challenge, the worker folds up to two adjacent
   pairs and evaluates the next round on their difference in the same
   pass. The [linear forms](../formal/LinearWires.lean) read the difference
   coordinate by coordinate, without allocating a third field row.
   The last challenge requires only a fold. The prover saves the rows
   needed for the commitment opening and reuses the final row for the
   gate check. The
   [GKR layers](src/gkr.rs) reduce the remaining gates to 64 slices.
   A further [sumcheck](src/flat/packing.rs) maps the virtual row layout
   onto the three committed strips.
5. The [wiring equations](src/flat/wiring.rs) fix the vote binding, key,
   counter, length, flags, padding, path order and root. A consumed
   output must equal the corresponding input word. The signature nodes
   themselves are witness values. A random row weighting and 18 column
   weights combine the fixed and copied words. A [second sumcheck](src/flat/links.rs)
   reduces this dot product to evaluations of the first strip.
   The prover groups six always-bound inputs together, then each
   of four message pairs, and keeps the four outputs separate.
   It moves the input column factors into the values and checks the
   destination masks before using the nine groups. Even an unbound
   input contributes to its grouped value because later folds mix
   rows with different masks. See the [folding identity](../formal/GroupedWiring.lean).
   The prover stores only active rows. When folding a lower row `a`
   and upper row `b` at challenge `t`, it adds `t / (1 + t)` times
   `b` to `a`. Missing upper rows need no writes. Both weights and
   values omit the same factor `1 + t`, so the prover carries its
   square into later messages. At `t = 1` it takes the upper row
   directly, including zero padding. [The normalized recurrence](../formal/Folds.lean)
   gives the same messages for all challenges.
   Each folded pair immediately contributes to the next message.
   The verifier still reconstructs all 18 weights independently
   from the statement and prefix.
6. The ring-switched hash claim, the wiring point claims and the
   out-of-domain claim share one WHIR opening with log inverse rate 1.
   Verification requires complete consumption of the transcript.

## Reusing lane evaluations

The first six WHIR rounds fold the committed lanes. Each lane is a
contiguous slice of the unencoded witness. Its contribution to these
rounds depends on the low coordinates of the opening point. The
[prover patch](whir-lanes.patch) can take those contributions directly
from the preceding reductions.

* The commitment routine retains the out-of-domain evaluation of each
  lane and combines them to give the original value sent after the root.
* For the ring claim, [BLAKE3](../native-blake3/src/engine.rs) saves
  the call folds at the lane boundary. Folding the remaining six word
  coordinates gives 64 field elements per lane, one per bit. The
  transpose of these slices supplies the 192 ring columns of the initial
  WHIR projection. Any wholly padded lane contributes zero.
* The wiring queries share their low coordinates across blocks. Fold
  the calls in each lane into 32 words. Combine the first strip's
  rows at the remaining call coordinates to recover the 18 I/O and
  14 carry words that enter the transcript. Sample the five word
  coordinates and use the same lane rows for the WHIR opening. Only
  the first strip supplies the transmitted values. The others also
  contribute to the cross terms when WHIR folds the lanes.

The prover recombines each column at its high coordinates and checks
agreement with the bound value before using the projection. These are
internal consistency checks. The verifier checks the resulting proof
independently of this optimization. The prover uses the ordinary projection from the
witness if the lane boundary precedes the switch to field rows or
if there are more than two lanes per block.

## Tradeoffs and scope

The proof discloses the roster and path metadata, 135,168 bytes at full
participation. No external signature file is needed to verify it. The
verifier's roster work and wiring calculation scale linearly with the
seat and signer counts. The [merge circuit](MERGE.md) proves the authentication
paths and row equations for multiple complete votes in one parent. There is no zero-knowledge guarantee.

This is an unaudited experimental composition. The existing Clean models
cover selected constraints. They do not establish end-to-end correctness
of this Rust proof system, including the new wiring, packing reduction
and transcript. Tests cover a saved full proof, sparse participation,
the strict quorum boundary, transcript changes and correctly computed
hashes in the wrong positions. See the [measurements](BLAKE3.md)
for timing boundaries and memory usage.
