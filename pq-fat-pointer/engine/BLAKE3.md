# BLINCS-128 with BLAKE3 throughout

The v3 [flat](FLAT.md) and [merge](MERGE.md) commands use standard
BLAKE3 throughout the proof protocol. Both machines passed the release
criteria. Median 1,024-signature proving time had to fall by at least 5%
on **each** host and the median merge time could not increase on either.

See [current proving measurements](PROVING.md) for subsequent optimizations.

## Paired results for the v3 rollout

Each cell is the median of 12 independent processes on the same machine.
One flat proof covers 1,024 signatures on a precommit. A 2-to-1 merge
starts with two completed full proofs covering different votes and 2,048
signatures. The parent checks both children before proving their openings.

| Host | Workload | Mixed hashes | BLAKE3 only | Time saved | Faster pairs |
| --- | --- | ---: | ---: | ---: | ---: |
| Intel Core i7-13700HX | [Flat](measurements/blake3/x64-flat.csv) | 2.38345 s | **1.90575 s** | 20.04% | 12/12 |
| Intel Core i7-13700HX | [Merge](measurements/blake3/x64-merge.csv) | 351.0835 ms | **94.139 ms** | 73.19% | 12/12 |
| Apple M4 Pro (Virtual) | [Flat](measurements/blake3/m4-flat.csv) | 1.78285 s | **1.61305 s** | 9.52% | 12/12 |
| Apple M4 Pro (Virtual) | [Merge](measurements/blake3/m4-merge.csv) | 224.9905 ms | **65.3555 ms** | 70.95% | 12/12 |

All 24 BLAKE3 flat processes finished under five seconds, including I/O
and the self-check. The slowest took 2.326 s on Intel and 1.718 s on
Apple. Individual prover samples are recorded to 0.1 ms for flat and
0.001 ms for merge. The extra digit in some medians comes from averaging
the two middle observations.

| BLAKE3 only | Proving range | Median process wall | Median separate verify | Median verify process | Peak prover RSS |
| --- | ---: | ---: | ---: | ---: | ---: |
| Intel flat | 1.7986–2.2864 s | 1.9412 s | 13.346 ms | 16.173 ms | 4.318 GiB |
| Intel merge | 86.240–146.599 ms | 116.337 ms | 18.351 ms | 21.336 ms | 261.8 MiB |
| Apple flat | 1.5615–1.6758 s | 1.6524 s | 5.208 ms | 9.009 ms | 4.224 GiB |
| Apple merge | 64.086–67.964 ms | 80.136 ms | 9.546 ms | 13.594 ms | 189.6 MiB |

The two flat proofs were **445,680 bytes** at height 10 and **445,264
bytes** at height 11 (median 445,472 bytes). The ordered parent was
**462,498 bytes**, including the child reductions and shared roster.
The mixed equivalents were 446,032, 445,744 and 520,922 bytes. Every
output matched the expected digest for its own format on both machines.

### What changed

* [Proof hashing](proof-hash/src/lib.rs) uses the standard keyed BLAKE3
  and XOF functions. The public 32-byte keys are distinct zero-padded
  domain names. Signatures, vote identity and the ordered roster retain
  their existing definitions. Old mixed-hash certificates require
  re-proving. The default CLI has no fallback verifier.
* The [leanVM patch](blake3-whir.patch) replaces the proof transcript,
  nonce search and Merkle hashes on both sides of WHIR. The Fiat–Shamir
  initialization hashes the protocol identifier and public input digest.
  Each step absorbs the previous 32-byte state and up to four 32-byte
  slots, then zero-pads to a full 64-byte block boundary. Each slot has
  three little-endian 64-bit limbs followed by a nonzero 64-bit tag,
  1 for observations or 4 for nonces. The first half of a 64-byte XOF
  output gives four words `a,b,c,d`. The sampled limbs are
  `a XOR d, b XOR d, c`. Grinding checks the low bits of `d`. The other
  half of the XOF becomes the next state. Profile 1 uses the original
  WHIR query counts and 17-bit grinding parameter.
* Full Merkle leaf images and 64-byte internal nodes are hashed in
  SIMD batches. Public leading zero blocks share a chaining value.
  The nonce search shares completed blocks and checks many standard
  BLAKE3 outputs per batch. The host enables native BLAKE3 dispatch,
  including four NEON lanes on Apple. The dependency is pinned because
  the low-level batch entry point is hidden in the Rust crate's API docs.
  [Equivalence tests](proof-hash/tests/standard.rs) compare batches,
  prefixes and tails against the ordinary library API.
* Flat proving records BLINCS calls directly, skipping advice used
  only by the historical VM. In this run the Intel median commitment
  time fell from 683 to 431 ms and opening from 518 to 291 ms. The
  corresponding Apple times fell from 513 to 412 ms and 359 to 291 ms.
  Stage medians need not add up to the total median.
* [Recursion](src/flat/recursion.rs) now proves the Merkle paths and
  row projections in one specialized packed trace. The verifier
  checks the public child reductions and one new proof. Repeated
  paths share nodes. This is a one-level recursive certificate.
  There is no separate Keccak VM proof in this path. Historical guest
  experiments and the upstream VM's Keccak instruction still exist.
* Large temporary arrays stay in leaf worker functions. The wiring
  reduction uses one level of parallel tasks. The final x64 release
  build passed ten 64-signature trials at each of 256 and 512 KiB
  worker stack size with identical proof bytes.

### Measurement conditions

The baseline is the latest mixed prover before this change,
`26086f97acc719ff3c36dc79ef7d9caba96d808e`. The following commit
`0c7dfa64` added reports only. The baseline includes the ARM64
optimizations beyond the earlier published `ed24bb3f` tree. The
candidate is `ce2443c7bb6d41a9956e69d3dc1b951783c1fe61`. CircleCI used
the same prover sources from temporary test commit `a59a385c`.
The test branch was removed. Both builds used `release-lto`, the
default Rayon pool and `RUST_MIN_STACK=8388608`. During development
one earlier Linux comparison stopped after a mixed-prover worker ran
out of stack. The final comparison restarted both builds from trial 1
with matching 8 MiB worker stacks. No interrupted trials were pooled
with the results.

* [Intel host record](measurements/blake3/x64-host.txt) — Linux under KVM,
  16 virtual CPUs, Rust 1.99.1, native CPU target. The benchmark capped
  process address space at 8 GiB and checked RSS.
* [Apple host record](measurements/blake3/m4-host.txt) — CircleCI reported
  `Apple M4 Pro (Virtual)`, macOS 26.3, six virtual CPUs, 28 GiB RAM,
  Rust 1.100.1 and the repository's Apple M1 instruction target. The
  harness checked peak RSS against 8 GiB after each proof. macOS had
  no enforced address-space cap. Swap usage was zero at the recorded
  checkpoints. The two preliminary flat proofs in the host log check
  the reference digests and lane count. They are outside the timed set.
  Across the 12 recorded Apple runs, the sample standard deviation
  divided by the mean was 2.23% for flat and 2.15% for merge.

Each pair used the same vote. The two heights followed a repeating
10, 11, 11, 10 pattern, so each build ran first equally often for each
height. The signed batches use public deterministic fixture keys and
passed native BLINCS-128 verification. The parent always takes height
10 then 11. Each output was self-checked and then verified in a new
process using only the public statement(s) and certificate. The harness
compared all input and output digests against the checked-in manifests.
The independent check uses the same verifier implementation.

`prove_s` and `prove_ms` measure proof construction. `process_us`
also includes startup, reading inputs, setup, self-check, writing the
proof and exit through the system timer. `separate_verify_ms` is the
fresh verifier's internal time. `verify_process_us` measures that
whole process. `opening_ms` in the merge CSV covers the VM or BLAKE3
authentication proof after preparation. Setup, fixture generation,
signing and transport are outside the proof timers. The evidence is
for these two votes and machines. It gives no worst-case latency guarantee.

## Reproduce the comparison

In `pq-fat-pointer/engine`, run `python3 check-blake3.py` to recheck
the committed measurements, pair ordering, vote and proof digests,
memory bounds and both release conditions. The script uses Python 3.10+
and the standard library. To re-run the measurements, use a full Git
checkout, Bash, Rust, Python and GNU time on Linux or BSD time on macOS.
Do this on an otherwise idle machine. Allow time for key generation.

```bash
set -euo pipefail
here=$PWD
tmp=$(mktemp -d)
git worktree add --detach "$tmp/old" 26086f97
export RUST_MIN_STACK=8388608
for build in mixed blake3; do
    dir="$here"
    if [ "$build" = mixed ]; then dir="$tmp/old/pq-fat-pointer/engine"; fi
    (cd "$dir"
     ./setup.sh
     cargo build --locked --profile release-lto --bin crosslink-engine
     cp target/release-lto/crosslink-engine "$tmp/$build")
    mkdir "$tmp/$build-refs"
done
cp measurements/arm64/full.sha256 "$tmp/mixed-refs/"
cp measurements/blake3/full.sha256 "$tmp/blake3-refs/"
cargo build --locked --release --manifest-path ../statement/Cargo.toml --example fixture
for h in 10 11; do
    ref="$tmp/mixed-refs/h$h"
    ../statement/target/release/examples/fixture 1024 "$ref.batch" "$ref.public" "$h"
    (cd ../lean && cargo run --locked --release -- check "$ref.batch")
    cp "$ref.batch" "$ref.public" "$tmp/blake3-refs/"
    for build in mixed blake3; do
        files="$tmp/$build-refs/h$h"
        "$tmp/$build" flat prove "$files.batch" "$files.proof"
        "$tmp/$build" flat verify "$files.public" "$files.proof"
    done
done
for kind in flat merge; do
    python3 bench-full-pairs.py "$kind" "$tmp/mixed-refs" "$tmp/$kind.csv" \
        "$tmp/mixed" "$tmp/blake3" --trials 12 --build-reference blake3 "$tmp/blake3-refs"
done
printf 'Logs and full references are in %s\n' "$tmp"
```

See the [kernel and Rust check log](../measurements/checks-ce2443c7.txt),
[formal scope](../formal/SECURITY.md) and [replay instructions](../formal/README.md).
These are partial proofs and implementation checks. The full proof system
is unaudited, with no end-to-end formal security claim and no zero-knowledge
guarantee.
