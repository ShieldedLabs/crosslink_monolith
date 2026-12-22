# Experimental Crosslink fat pointers

The active experiment is [full 2-to-1 recursion](verification/recursion/full/README.md).
A relay checks two [v5 flat certificates](verification/compact/v5/README.md)
and proves both complete verifications. Each child must satisfy its own
strict stake quorum. The recipient supplies the expected configuration,
two ordered 238-byte statements and one parent proof. The roster, hints,
child proofs and raw signatures stay out of the recipient interface.
A parent cannot be another parent's child in this experiment.

* [Intel parent measurements](measurements/2026-12-22-full-pair/MEMORY.md#published-intel-parent-medians)
  and [flat and Apple results](measurements/2026-12-22-v5/README.md) record
  the exact build and inputs for each workload.
* [The Lean relation](verification/compact/v5/FULL.md) and
  [circuit review](verification/recursion/full/REVIEW.md) distinguish
  checked properties from the remaining native and circuit obligations.
  The [dependency graph](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules)
  separates human decisions, declaration review and machine checks.
  This research code is unaudited. End-to-end security and complete
  correspondence with the optimized verifier remain open.
* The [frozen M3 feasibility study](verification/protocol/feasibility/README.md)
  covers flat certificates only. See the [replay instructions](verification/README.md#reproduce-the-published-release-in-one-command)
  for that evidence and [the v5 checks](verification/compact/v5/README.md#reproduction)
  for the current overlay.

## Default v3 command line

The [default Rust engine](engine/README.md) proves a BLINCS-128 quorum
on one vote, or merges several proven votes into one certificate. It uses
standard BLAKE3 for signatures, the roster, commitments and the proof
transcript. It reuses leanVM's binary-field and WHIR machinery with a
specialized circuit. See [paired full-size benchmarks](engine/PROVING.md)
for timing, memory, proof sizes and reproducible inputs on Linux and macOS.

* [Flat](engine/FLAT.md) takes up to 1,024 signatures and emits one
  non-recursive proof.
* [Merge](engine/MERGE.md) checks two to eight flat proofs and emits
  one partial WHIR merge. Its recipient still checks public child reductions.
  Two full votes represent 2,048 signatures.
  Each vote must pass its own quorum. A parent accepts only flat children.

Pin the vote, seat count, ordered roster commitment and proof profile
from consensus. Require the exact proof-bound bitmap and check a
caller-supplied bitmap when the context fixes one. Verification checks distinct roster keys
and signed stake strictly above two thirds. Proofs reveal roster and
path data. This is an unaudited research prototype with [partial formal
verification](formal/SECURITY.md) and no zero-knowledge requirement.
The v3 engine requires new proofs for earlier mixed-hash statements.

Verify the saved full-size proof from this directory with stable Rust.

```sh
cd engine
./setup.sh
cargo run --locked --release -- flat verify ../lean/tests/vectors/packed-1024.public tests/vectors/flat-1024.proof
```

## Earlier execution-proof experiments

The remaining examples exercise separate historical prototypes. They have
their own proof formats and are outside the v3 benchmark. Use the included
deterministic test keys for development only.

```sh
cd lean
cargo test --locked --release
cargo run --locked --release -- verify tests/vectors/pair.public tests/vectors/pair.proof
cargo run --locked --release -- prove tests/vectors/pair.batch /tmp/pair.proof
cargo test --locked --release --test aggregate -- --ignored --nocapture
```

The last test proves a fresh pair using separate workers' files. To generate
a larger batch from the project directory, run
`cargo run --release --manifest-path statement/Cargo.toml --example fixture -- 1024 /tmp/v.batch /tmp/v.public`.
The `check BATCH` command performs native validation alone.

## Native BLAKE3 experiment

The [single-commitment engine](engine/README.md) moves BLAKE3 out of
the guest proof verifier. It compares direct sumcheck and a layered
GKR reduction on one through eight seats. For a tree of recursive
proofs use the batch guest below.

## Batched BLINCS-128

Select `batch` for recursive aggregation. One sumcheck and one
WHIR opening cover up to eight seats. The guest checks the original
BLAKE3 votes, roster, public bitmap and strict stake quorum. It uses
the same log inverse rate of 1 for inner and outer proofs. Each guest
has a distinct verifier identity. See [timings](BENCHMARKS.md).

Run from `lean/` with a deterministic eight-seat test fixture.

```sh
cargo build --release --locked
cargo run --release --manifest-path ../statement/Cargo.toml --example fixture -- 8 /tmp/b.batch /tmp/b.public
target/release/crosslink-lean batch prove /tmp/b.batch /tmp/b.proof
target/release/crosslink-lean batch verify /tmp/b.public /tmp/b.proof
target/release/crosslink-lean batch verify tests/vectors/packed-1024.public tests/vectors/batch-1024.proof
cargo test --release --locked --lib batch_guest_constraints -- --ignored
cargo test --release --locked --test batch
```

The [host](lean/src/batch.rs) allocates 561 compression slots per
seat. Unselected and padded entries use valid dummy compressions.
Each 128-bit column of a seat is contiguous for direct lookup. The
[guest](lean/guest/batch.py) hashes chunks of 153 cells, then a separate
roster chunk of two records per seat in binary heap order with slot zero
reserved. It hashes all these digests before sampling challenges, checks
the folded I/O and gates, and verifies the opening. The [vote checks](lean/guest/batch_blincs.py)
reuse the compact WOTS rank schedule with BLAKE3 table reads. The
[tree](lean/guest/batch_tree.py) reconstructs positions, roster and bitmap
and accumulates stake in the exponent. One proof leaves each worker.

Use `batch subtree BATCH START WIDTH DIR` for a worker, then
`batch join BATCH START WIDTH DIR FAN` with 2, 4 or 8 consecutive,
equally sized child proofs. Files are named `node-START-WIDTH`.
Without an explicit fan-in, the host uses `clamp(WIDTH / 8, 2, 8)`.
Automatic proving stops at eight positions per leaf. A 1,024-seat tree
therefore has 128 leaves and successive levels of 64, 8 and 1 merges.
For optimization runs use two to eight signatures and force smaller
worker ranges to exercise recursion.

## Packed BLINCS-128 with recursive BLAKE3 verification

Use `packed` to reproduce the earlier measurements. This mode uses the original BLINCS-128
signatures, vote identity, public keys, ordered roster and stake rules. It
uses leanVM's Keccak for transcript and internal commitment operations.
All signature hashes and roster hashes use BLAKE3. Verification requires
one root proof and the public statement. The verifier selects the program
explicitly, so a proof for a benchmark guest cannot select its own rules.

Run from `lean/` after building with `cargo build --locked --release`.
The last two commands use the generated 1,024-seat fixture above.

```sh
target/release/crosslink-lean packed prove tests/vectors/pair.batch /tmp/pair.packed
target/release/crosslink-lean packed verify tests/vectors/pair.public /tmp/pair.packed
target/release/crosslink-lean packed verify tests/vectors/packed-1024.public tests/vectors/packed-1024.proof
cargo test --release --locked --lib packed_guest_constraints -- --ignored
cargo test --release --locked --test packed -- --include-ignored
target/release/crosslink-lean packed prove /tmp/v.batch /tmp/v.proof
target/release/crosslink-lean packed verify /tmp/v.public /tmp/v.proof
```

### How compression fits inside the proof

1. Each selected seat makes 561 real calls, including the vote binding.
   The host fills four spare records with the first valid call, then
   repeats the final record to fit the 1,024-row bit commitment. The
   [native Rust component](native-blake3/src/recursive.rs) builds a
   sumcheck and packed WHIR opening for that table.
2. The [zkDSL verifier](lean/guest/packed.py) hashes the ordered records
   before drawing any batching challenges. It checks all 36 input and
   output columns at the random call point, evaluates the 10,752 carry
   constraints and 256 output constraints on folded columns, then checks
   all 64 bit slices, ring switching, the out-of-domain claim and WHIR.
   The guest uses these same records for the addressed BLINCS calls.
   The table and inner proof are witnesses to the VM proof. They stay
   with the prover. The protocol offers no zero-knowledge guarantee.
3. [Roster arithmetic](lean/guest/roster.py) uses one shared byte lookup
   table per VM job. A [leaf](lean/guest/packed_tree.py) checks up to two
   roster entries. Each merge verifies two, four or eight child proofs
   and reconstructs every binary roster node between them. The root
   enforces the strict stake threshold and binds the bitmap and vote.
4. The ordinary leanVM verifier checks the final execution and deferred
   bytecode claim against the packed program. The [Clean proofs](formal/README.md)
   cover selected constraints including the full adder. The integrated
   protocol has no end-to-end formal proof or independent audit.

### Parallel workers

A worker can run `packed subtree BATCH START WIDTH DIR` for an aligned
range. The output is `DIR/node-START-WIDTH`. To merge from disk, run
`packed join BATCH START WIDTH DIR` after all child files have arrived.
The width is the number of roster positions including any padding.
For widths 2, 4, 8 and 16 or more, join expects 2, 2, 4 and 8 equally
sized children respectively. Each worker needs the original batch.

For 1,024 positions, assign one 128-position subtree to each of eight
workers at starts 0, 128, 256, 384, 512, 640, 768 and 896. Collect the
eight files into a fresh directory. The final coordinator runs
`packed join BATCH 0 1024 DIR` and returns `DIR/node-0-1024`.
Alternatively distribute all 512 two-position jobs, then merge in
successive rounds of widths 16, 128 and 1,024.

## Reference BLAKE3 circuit without the packed component

* Each signature needs 560 BLAKE3 compressions plus one to bind the vote
  to the full public key. Five independent proofs each check 113 calls.
  Four extra slots repeat a valid call. Each record authenticates all
  36 words including the counter, length, flags and eight output words.
* A signed entry verifies the five proofs, looks up the calls in its own
  execution of FORS, WOTS and the hypertree, and checks the public key.
  An unsigned entry contributes its weight only to the total. Padding is
  constrained to positions after the declared roster length.
* A parent verifies two children for specific left and right indices with
  equal widths. It recomputes the roster and bitmap roots and sums stake.
  The root proves that three times signed stake exceeds twice total stake.
  The verifier recomputes the bitmap digest and checks the final deferred
  bytecode evaluation. All levels bind the same program and vote identity.

A worker can run `group BATCH ENTRY GROUP DIR` for each zero-based group
0 through 4, then `join BATCH ENTRY 1 DIR` once those files exist.
Use `join BATCH START WIDTH DIR` up the tree with doubled widths and
aligned starts. A worker can also prove a whole subtree directly with
`subtree BATCH START WIDTH DIR`. Each step checks its inputs. Use a fresh
directory and schedule parents after all child files are complete. Workers
currently require the batch file. A verifier only needs the public statement
and the root file `node-0-WIDTH`.

See [measurements](BENCHMARKS.md), [Clean proofs and their scope](formal/README.md)
and [upstream source attribution](lean/UPSTREAM.md).

## Experimental native BLAKE3 certificates

The [Rust component](native-blake3/README.md) batches up to 1,024 compression
calls per proof. This mode retains the original BLINCS keys and signatures.
Run these commands from the lean directory. The last one uses the large
fixture generated above and times the compression component in isolation.

```sh
cargo test --release --locked --lib native_roundtrip -- --ignored
cargo run --release --locked -- native prove tests/vectors/pair.batch /tmp/pair.native
cargo run --release --locked -- native verify tests/vectors/pair.public /tmp/pair.native
cargo run --release --locked -- native hashes /tmp/v.batch
```

The recursive guest binds each vote to its ordered compression records.
Merges bind both child commitments. The external verifier reconstructs
the root from the bitmap and records, verifies the vote proof against
that root and verifies each compression proof against the corresponding
records. The certificate exposes intermediate values and grows linearly
with the signer count. Use the packed or default path for a single recursive proof.
The Clean models do not cover this new proof protocol.

The wire format starts with ASCII `CLB3v001`, then a length-prefixed
recursive proof, 561 consecutive 144-byte records per set bitmap bit in
roster order, and one length-prefixed WHIR proof per consecutive group
of up to 1,024 records. Lengths are little-endian u32 byte counts.
The verifier rejects trailing bytes.

## Keccak benchmark

This experiment replaces the BLINCS hash calls with native Keccak-256,
including the hash binding the vote to the public key. The key and
signature formats, tree heights, address layout and WOTS selection rules
are unchanged. These signatures require their own keys. The benchmark
guest accepts full participation only, so every strictly positive stake
is signed. See [benchmark results](BENCHMARKS.md).

To verify the saved 1,024-vote certificate without regenerating keys, run
from `pq-fat-pointer/lean` with the same pinned sources.

```sh
cargo run --locked --release -- keccak verify tests/vectors/keccak-1024.public tests/vectors/keccak-1024.proof
```

To reproduce both runs from `pq-fat-pointer`, generate a batch, independently
derive its public statement and check the proof against that statement.

```sh
cd keccak-fixture
RUSTFLAGS='-C target-cpu=native' RAYON_NUM_THREADS=15 cargo run --release --locked -- 1024 /tmp/k.batch /tmp/expected.public
cd ../lean
cargo build --release --locked
target/release/crosslink-lean keccak prove /tmp/k.batch 1024 64 4 /tmp/k64
target/release/crosslink-lean keccak prove /tmp/k.batch 1024 32 8 /tmp/k32
for prefix in /tmp/k64 /tmp/k32; do
    cmp /tmp/expected.public "$prefix.public"
    target/release/crosslink-lean keccak verify /tmp/expected.public "$prefix.proof"
done
```

The benchmark uses the same BLAKE3 vote identity. Its [signer](keccak-fixture/README.md)
frames each Keccak input with a 32-byte key, the 64-bit counter and the
64-bit byte length, both little-endian. The guest checks all 561 calls per
vote. Each roster leaf hashes the concatenation of 1 as a little-endian
128-bit integer, the 48-byte key, and the 32-bit positive stake extended
to 128 bits little-endian. Each branch hashes its two ordered child hashes.
The verifier binds the roster size and requires every signer bit set with
all unused bits clear. As with the BLAKE3 prover, the verifier must obtain
the trusted roster and vote independently. This benchmark variant is outside
the Clean model.

### Eight-worker Keccak run

Use the same batch on all workers and a trusted, independently generated
public statement on the merger. From the lean directory, distribute one
iteration per machine or reproduce the test sequentially with Bash.

```bash
bin=target/release/crosslink-lean
for i in {0..7}; do
    "$bin" keccak worker /tmp/k.batch "$i" 8 "/tmp/child-$i"
done
"$bin" keccak merge /tmp/expected.public /tmp/root.proof /tmp/child-{0..7}
"$bin" keccak verify /tmp/expected.public /tmp/root.proof
```

Each child file contains its roster subtree digest and proof. The merger
checks their order against the expected roster before verifying and proving
the children. It needs no validator signatures.
