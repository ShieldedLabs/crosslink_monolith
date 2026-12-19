# Experimental Crosslink fat pointers

This branch uses leanVM to prove BLINCS-128 votes. The Rust host generates
witnesses for the zkDSL program in [lean/guest](lean/guest). Default verification
takes a vote, roster length, 32-byte ordered roster commitment, 1024-bit
signer bitmap and a single recursive proof. Pin the vote and roster from
consensus. Key uniqueness is a roster admission requirement. This is an
unaudited research prototype with no zero knowledge requirement.

Run from this directory on a modern CPU with a recent stable Rust compiler.
Use the included deterministic test batch only for development.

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

## How the proof works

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
with the signer count. Use the default path for a single recursive proof.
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
