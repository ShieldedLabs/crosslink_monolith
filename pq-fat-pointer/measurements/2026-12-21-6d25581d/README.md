# BLINCS-128 flat and merge measurements · 21 December 2026

We timed the [v3 engine at 6d25581d](https://github.com/ShieldedLabs/crosslink_monolith/tree/6d25581da3c41b43c1e8a5defb49fd030744cca2/pq-fat-pointer/engine) with the default proving settings. Each row reports independent medians across all trials in that row. Flat proofs cover 1,024 signed precommits for one vote. A merge starts with two completed proofs for different votes and covers 2,048 signatures. Its timer excludes the cost of proving the two children.

| Machine | Operation | Runs | Prove | Process wall time | Separate verification | Proof size | Peak RSS |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Intel Core i7-13700HX laptop | Flat | 24 | 1.738 s | 1.773 s | 7.531 ms | 445.5 kB | 4.34 GiB |
| Intel Core i7-13700HX laptop | Merge | 24 | 78.1 ms | 94.2 ms | 12.584 ms | 462.5 kB | 211.4 MiB |
| Apple M4 Pro (CircleCI) | Flat | 36 | 1.482 s | 1.526 s | 4.232 ms | 445.5 kB | 4.24 GiB |
| Apple M4 Pro (CircleCI) | Merge | 36 | 70.4 ms | 85.7 ms | 8.897 ms | 462.5 kB | 160.4 MiB |

All 60 flat proofs finished within five seconds of process launch. This result covers two specific signed votes. It gives no worst-case bound. The flat verification project excludes recursion. The merge rows measure the existing implementation only.

[Hardware medians](hardware-medians.csv) · [Intel flat](flat-1024.csv) · [Intel merge](merge-2x1024.csv) · [Additional Intel merge sample](intel-merge-check.csv)

## What the clocks measure

* Each run starts a process to generate one proof. Its internal proving timer excludes its self-check. For a merge it includes checking both children and proving their joint trace. Wall time includes startup, input, setup, proving, writing the result, the self-check and exit.
* Another process verifies the result from the proof and the public statements alone. The table reports its internal verification time. The verifier uses the same implementation. Timing excludes building the software, generating signatures and network transport.
* One roster of 1,024 members signed at heights 10 and 11. Flat runs cycle through heights 10, 11, 11, 10. Each checks 574,464 BLAKE3 calls. Each merge takes the two proofs in ascending height order. Every proof matched its [expected SHA-256 digest](../../engine/measurements/blake3/full.sha256) and byte count. The two machines produced the same bytes for each input. Proof sizes use decimal kilobytes. With two equally represented inputs the median size is the mean of the two central sizes.
* The [measurement program](../../engine/bench-full-pairs.py) records process peak RSS using [platform-specific counters](../../engine/bench_resources.py). Individual timings and component medians do not sum to the median total.

## Hosts and checks

The Intel laptop ran Linux under KVM with 16 virtual CPUs, Rust 1.99.1 and an 8 GiB per-process address-space limit. We ran the timing jobs separately from the Lean builds. We also ran [80 more merges](check-merge.py) and verified each proof using a separately compiled copy of the v3 verifier. The median proving time for that check was 75.203 ms. We excluded all 80 from the main sample.

CircleCI jobs 17, 18 and 19 each ran 12 flat proofs and 12 merges. Each job reported `Apple M4 Pro (Virtual)` with six virtual CPUs, 28 GiB of memory, macOS 26.3, Xcode image 26.4.1 and Rust 1.100.1. We pooled all 36 measurements per operation. On macOS we measured RSS without imposing a virtual address limit. RSS does not establish a bound on all GPU allocations.

Each job found the default Metal device `Apple Paravirtual device`. With `CROSSLINK_GPU_TRACE=1` we saw both `gpu leaves:` and `gpu parents:` on each full vote. A height 10 proof generated with `CROSSLINK_NO_GPU=1` verified and matched its Metal counterpart byte for byte. The timed sample used the default settings. It excludes the device probes, trace runs and CPU controls.

A separate x86-64 interoperability check used [b089a90d](https://github.com/ShieldedLabs/crosslink_monolith/commit/b089a90da1460c7cc79fee0ce71496e9e374621e). Both builds verified the two flat proofs, and both verified the same parent. All three digests matched. The table reports only the timed revision, `6d25581d`.

## Reproduce the main sample

Use a disposable checkout at commit `6d25581da3c41b43c1e8a5defb49fd030744cca2`. Start in `pq-fat-pointer` on a machine with the platform toolchain, Rust and Python 3. The build uses leanVM `029b584a0d74aa62dd1868b7aabda2a5ed406f16` with the patches applied by [setup.sh](../../engine/setup.sh). In the recorded checkout, the engine Git tree was `825e8d4b6da76ee0d8d00335ace690d65a8def69` and the native BLAKE3 tree was `226172afcfbd1b89e46d6230155691c0e18f9ff6`.

```bash
set -euo pipefail
export RUST_MIN_STACK=8388608
unset CROSSLINK_GPU_TRACE CROSSLINK_NO_GPU RAYON_NUM_THREADS CROSSLINK_POOL_THREADS
root=$PWD
work=$(mktemp -d)
mkdir "$work/refs"
cp engine/measurements/blake3/full.sha256 "$work/refs"
(cd engine && bash setup.sh && cargo build --locked --release --bin crosslink-engine)
cp engine/target/release/crosslink-engine "$work/blake3"
(cd statement && cargo build --release --locked --example fixture)
for h in 10 11; do
    statement/target/release/examples/fixture 1024 "$work/refs/h$h.batch" "$work/refs/h$h.public" "$h"
    "$work/blake3" flat prove "$work/refs/h$h.batch" "$work/refs/h$h.proof"
    "$work/blake3" flat verify "$work/refs/h$h.public" "$work/refs/h$h.proof"
done
cd "$work"
trials=24
if [[ $(uname -s) = Darwin ]]; then trials=12; fi
for kind in flat merge; do
    python3 "$root/engine/bench-full-pairs.py" "$kind" refs "$kind.csv" blake3 --trials "$trials"
done
```

On Apple run the sample on three separate machines of the same class. Pool each operation's rows before computing each column median. On Intel the additional sample can be run in `$work` with `PYTHONPATH="$root/engine" python3 /path/to/check-merge.py blake3 /path/to/separate-verifier refs extra.csv`. The separate verifier was built with [the vector adapter](../../verification/protocol/issued-only/native.sh) in another checkout. The standard CLI handles verification in both builds.
