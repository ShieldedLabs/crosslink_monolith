# Experimental Keccak BLINCS fixtures

Generate reproducible, fully signed benchmark batches in the same bincode
format as the statement crate's fixture example. These keys are derived from
public seat numbers. Never use them outside tests.

```sh
export RUSTFLAGS='-C target-cpu=native'
export RAYON_NUM_THREADS=8
cargo run --release --locked -- 1024 /tmp/pq-keccak-1024.batch /tmp/pq-keccak-1024.public
cargo run --release --locked -- check /tmp/pq-keccak-1024.batch
cargo test --release --locked
```

The benchmark keeps the prototype's key and signature layout, FORS and WOTS
parameters, and address assignments. Each signature hash uses Keccak-256
over the concatenation of the 32-byte key, little-endian 64-bit counter,
little-endian 64-bit byte length, and exactly that many input bytes. For the
seat message the key is the vote identity, the counter is zero and the input
is the 48-byte public key. The vote identity and deterministic fixture seed
expansion still use BLAKE3.

The resulting signatures and keys are specific to this experimental variant.
The `.public` file uses the Keccak benchmark roster commitment.
Use a power of two for the number of signatures. The `check` command verifies the signer bitmap,
roster and all signatures of an all-selected local fixture. Fixture generation
and these native checks are separate from proof generation and verification.
