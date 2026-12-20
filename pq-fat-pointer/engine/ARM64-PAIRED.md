# ARM64 paired proving benchmarks

**Historical results.** See the [BLAKE3-only engine](BLAKE3.md) for current
full-size results, methodology and commands. The timing and proof-format
details below refer to earlier builds.

The baseline is `ed24bb3f` built with the standard release profile. The
candidate is `26086f97` built with `release-lto`. Each full proof ran in
its own process. Tables report the median time and the highest resident
memory usage across trials. Percentage change is the candidate median
divided by the baseline median, minus one.

## Virtual M1 on GitHub Actions

On [one GitHub Actions runner](https://github.com/ShieldedLabs/crosslink_monolith/actions/runs/50553090170),
median proving time decreased **0.57%**. The change was small relative
to the variation across runs. There is no clear speedup on this VM.
Neither build proved a 1,024-signature vote within five seconds.

| [Flat proofs](measurements/arm64/paired-m1-flat.csv) | Prove | Wall | Separate verification | Peak RSS | Prove range |
|---|---:|---:|---:|---:|---:|
| Baseline | 8.2576 s | 8.301 s | 16.69 ms | 4.19 GiB | 5.165–23.253 s |
| Candidate | 8.21065 s | 8.328 s | 17.60 ms | 4.22 GiB | 5.304–20.098 s |

The [host](measurements/arm64/paired-m1-host.txt) reported Apple M1
(Virtual), three vCPUs, 7 GiB RAM and macOS 15.8.3. Both builds used
Rust 1.100.1 and the Apple M1 target. The candidate won 7 of 12 pairs.
The median of the 12 individual percentage changes was −7.63%, which
is a different statistic from the ratio of the two medians. All 24
proofs verified. The runner reported zero swap usage at both snapshots.

The comparison changed direction over time. In the first six pairs the
baseline and candidate medians were 9.49 and 13.59 s. In the last six
they were 7.00 and 5.57 s. Both halves had the same number of votes at
each height. The headline figures include every run. Physical MacBook
performance remains unmeasured.

## Raspberry Pi 5 development measurements

The Pi's median proving time fell **11.40%** for one flat proof
and **10.38%** for a 2-to-1 recursive merge. The candidate was faster
in all 10 flat pairs and all 10 recursive pairs. Both builds
missed the five-second goal for flat proofs on this board.

| Workload and build | Prove | Wall | Separate verification | Peak RSS |
|---|---:|---:|---:|---:|
| 1,024 signatures, baseline | 29.633 s | 29.821 s | 48.03 ms | 4.22 GiB |
| [1,024 signatures, candidate](measurements/arm64/pi5-flat.csv) | 26.256 s | 26.442 s | 48.34 ms | 4.22 GiB |
| 2 × 1,024 signatures, baseline | 3.288 s | 3.560 s | 104.02 ms | 0.59 GiB |
| [2 × 1,024 signatures, candidate](measurements/arm64/pi5-merge.csv) | 2.947 s | 3.216 s | 106.35 ms | 0.59 GiB |

Candidate flat proofs took 26.196–26.363 s. The slowest was still
3.23 s faster than the fastest baseline run. The largest reductions
came from the BLAKE3 sumcheck, the WHIR opening and commitment
construction.

| Flat proving phase | Baseline median | Candidate median |
|---|---:|---:|
| Witness preparation | 0.504 s | 0.495 s |
| Commitment | 10.540 s | 9.652 s |
| BLAKE3 sumcheck | 11.069 s | 9.773 s |
| Wiring | 0.457 s | 0.367 s |
| Opening | 7.053 s | 5.976 s |

The median of the total is computed separately from the phase medians.

[This 8 GiB Pi 5](measurements/arm64/pi5-host.txt) ran Debian 13 with 16
KiB pages, 7.87 GiB of kernel-reported RAM and 2 GiB of configured swap.
No measured proof incurred a major page fault. Both versions ran under
the same 8 GiB address-space limit with inputs and outputs on tmpfs. CPU
affinity for proofs and checks was fixed to CPUs 0 and 2 out of four
Cortex-A76 cores rated at 2.4 GHz. The board used its existing frequency
governor.

A four-core trial left the firmware's historical undervoltage and
throttling flags set. A three-core pilot reached 80.4 °C and was stopped.
Both were excluded before the measured series. The paired runner waited
for the temperature to fall to 57 °C before flat proofs and 64.5 °C
before merges. It sampled temperature and firmware flags about every
250 ms with an abort threshold of 79 °C. All retained trials reported
`0x50000`, the previous warnings with no active flags at sampling time.
See the [firmware flag definitions](https://www.raspberrypi.com/documentation/computers/os.html#get_throttled).
This is a two-core development measurement. The board may perform
differently with more cooling and a different supply.

## What changed

The [ARM64 BLAKE3 code](../native-blake3/src/sumcheck.rs) indexes
the product table directly with the two four-bit operands. It writes
both orders of each nonzero product and keeps the zero rows and columns
at zero. The five histograms occupy 30 KiB on ARM64. Other architectures
keep the compact layout.

ARM64 now builds field rows after seven rounds, with 128 calls per
row. It can skip the expensive 128-call difference lookup. The extra
rows reuse the same packed allocation. Even in the worst case, nine
packed planes hold five field rows including their selectors.
The public minimum opening boundary stays at eight rounds on all CPUs.

The [Keccak patch](arm-keccak.patch) rotates two 64-bit lanes with a
right shift and a NEON shift-left-insert on ARM64 CPUs without SHA3.
The Pi uses that path. CPUs with SHA3 keep the existing instructions.
The [WHIR patch](arm-whir.patch) completes small retained codewords
in place on ARM64. macOS already retained those codewords. On Linux
ARM64 the planner tries a 256 KiB tile only where the transform still
fits in at most one gathered pass plus the deep pass. This leaves room
for twiddles and scratch in the Pi's 512 KiB per-core L2.

The virtual M1 reported SHA3 support and already kept the complete
codewords on macOS. Its comparison therefore tested the BLAKE3 table
and row changes plus the build profile. The Pi also used the new NEON
rotation and WHIR settings. Its speedup cannot be applied directly to
Apple hardware.

The optional `release-lto` profile requests fat link-time optimization
with one code generation unit. All full-size pairs use
the same BLINCS-128 parameters, full signature checks, WHIR profile 1,
transcript and proof format. The comparison measures the combined
effect of the source and build changes.

## Measurements and independent checks

The [paired runner](bench-full-pairs.py) starts a new process for each
proof and reverses build order on every pair. Both builds use identical
inputs within a pair. Flat heights repeat 10, 11, 11, 10 to balance the
build order. At each height all 1,024 validators sign the same vote
using deterministic test keys. Each proof covers 574,464 BLAKE3 calls.
The laptop independently checked the 2,048 BLINCS signatures, both
roster commitments and both quorums.

The flat timer includes witness preparation, commitment, the BLAKE3
sumcheck, wiring checks and opening. A merge starts from two completed
1,024-signature proofs in height order and includes checking the children.
Its proving time excludes one-time program setup. Wall time runs from
launch to exit including I/O, setup and the built-in output check.
The separate verification column measures the verifier in a new process,
excluding startup and setup. Compilation, signing, cooldowns and this
separate check are outside the prover wall time.

Each trial checks the length, matches the output to the [x64 reference
digests](measurements/arm64/full.sha256) and independently verifies the
proof with a fresh process using the public statements. Flat proofs
are 446,032 bytes at height 10 and 445,744 bytes at height 11. The
recursive certificate is 520,922 bytes. The x64 and emulated ARM64
verifiers accepted both children and their parent. They rejected a
wrong height, reversed child statements and a single-byte mutation of
either type of proof.

### Small Pi experiments

These runs used two cores, four alternating pairs per case, and five
short 64-signature verifications before each timing to bring the CPU
out of idle. The references differ across experiments. Each row compares
one step in the 64-signature flat prover. Timings are medians in
milliseconds. `m` in the small CSV files means a merge of two eight-signature
proofs. The full-size series above has its own sampling protocol.

| Change | Before | After | Raw columns |
|---|---:|---:|---|
| Direct nibble table and small retained codewords | 2,090.95 | 2,030.75 | [base → tabkeep](measurements/arm64/pi5-cg.csv) |
| Link-time optimization | 2,030.75 | 1,994.25 | [tabkeep → lto](measurements/arm64/pi5-cg.csv) |
| NEON shift-left-insert | 1,995.85 | 1,875.10 | [lto → sli](measurements/arm64/pi5-sli.csv) |
| Field rows after seven rounds | 1,872.20 | 1,833.15 | [sli → d7](measurements/arm64/pi5-dense.csv) |
| Cache-sized tiles where a second gathered pass is unnecessary | 1,826.95 | 1,791.60 | [fast → split](measurements/arm64/pi5-split.csv) |

Switching at six rounds raised peak RSS to 358.6 MiB on 64 signatures
and proved slower than switching at seven. Training the compiler on
eight and 32 signatures and a small merge [added time](measurements/arm64/pi5-cg2.csv)
to the LTO build. Neither experiment is enabled.

The [x64 control](measurements/arm64/paired-x64-small.csv) used the
ordinary release profile on the same 16-vCPU Linux laptop VM for both
revisions. In 32 pairs per size, the 16-signature medians were
113.45 and 108.80 ms. The 64-signature medians were 201.10 and 198.70 ms.
The candidate won 15 of 32 pairs at 64, so the data give little evidence
of a systematic change there.

### Verification scope

[Lean bucket proofs](../formal/Buckets.lean) show that both table layouts
give the same weighted sum and that every supported trace fits the packed
workspace. [The rotation lemma](../formal/Encoding.lean) proves the
64-bit shift-and-insert identity. These lemmas cover the modeled
operations. The compiler, native instructions, memory management and
the full cryptographic protocol still have their own [assumptions and
open obligations](../formal/SECURITY.md).

Leap 4.35-0.10 checked the edits during development. The final
`../formal/check-agreement.sh --replay-imports` used stock Lean 4.35.0
in a clean directory, with local artifact caching disabled. It rebuilt
all local modules, audited 2,255 declarations in 38 modules, replayed
the modules and replayed the full audit import closure with
`leanchecker --fresh`. Stock Lean also executed the vector generators
because Leap does not accept `--run`. All ten named Rust agreement
checks passed, including checks against Clean. The streamed comparisons
covered 1,122 compressions, 16 corrupted rows and all 11,905 columns
of the BLAKE3 wiring matrix.

## Recompute the reported medians

Run this from `pq-fat-pointer/engine` with Python 3. The last two columns
show the percentage change and the number of pairs the candidate won.

```sh
python3 - <<'PY'
from csv import DictReader
from pathlib import Path
from statistics import median

root = Path("measurements/arm64")
for name in ("pi5-flat", "pi5-merge", "paired-m1-flat"):
    with (root / f"{name}.csv").open() as f:
        rows = list(DictReader(f))
    times = {"base": [], "tuned": []}
    for row in rows:
        t = (float(row["prove_ms"]) / 1000 if "prove_ms" in row
             else float(row["prove_s"]))
        times[row["build"]].append(t)
    a, b = times["base"], times["tuned"]
    assert len(a) == len(b)
    change = 100 * (median(b) / median(a) - 1)
    wins = sum(y < x for x, y in zip(a, b))
    print(name, median(a), median(b), f"{change:+.2f}%", f"{wins}/{len(a)}")
PY
```

## Reproduce the comparison

Use `ed24bb3f` as the baseline and `26086f97` for the candidate.
Run `./setup.sh` in `pq-fat-pointer/engine` in each checkout, then select
the build command for that checkout. Use the same Rust toolchain for
both. If cross-compiling, export the variables below before building.

```sh
./setup.sh
cargo build --locked --release --bin crosslink-engine            # baseline
cargo build --locked --profile release-lto --bin crosslink-engine  # candidate
```

The candidate's profile works with Cargo's existing CPU selection. For
the Pi, both executables were cross-compiled with Rust 1.99.1, GNU
AArch64 GCC 15.3 and the following environment. When cross-compiling,
take the binaries from the `target/aarch64-unknown-linux-gnu` directory
and strip both with the target's strip tool. Use a sysroot compatible
with the board. The dynamic loader on the measured Pi is
`/lib/ld-linux-aarch64.so.1`.

```sh
export CARGO_BUILD_TARGET=aarch64-unknown-linux-gnu
export CC_aarch64_unknown_linux_gnu=aarch64-unknown-linux-gnu-gcc
export AR_aarch64_unknown_linux_gnu=aarch64-unknown-linux-gnu-ar
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER="$CC_aarch64_unknown_linux_gnu"
export RUSTFLAGS="-Ctarget-cpu=cortex-a76 -Clink-arg=-Wl,--dynamic-linker=/lib/ld-linux-aarch64.so.1"
export JEMALLOC_SYS_WITH_LG_PAGE=14
```

To prepare inputs on the host, use a native shell without the
cross-compile settings. From the candidate engine directory, generate
the signed batches, verify them directly and make both child proofs.
The runner checks the files against the existing digest manifest.

```sh
mkdir ref
cp measurements/arm64/full.sha256 ref/
cargo build --locked --release --bin crosslink-engine
(cd ../statement && cargo build --locked --release --example fixture)
(cd ../lean && cargo build --locked --release --bin crosslink-lean)
for h in 10 11; do
    ../statement/target/release/examples/fixture 1024 "ref/h$h.batch" "ref/h$h.public" "$h"
    ../lean/target/release/crosslink-lean check "ref/h$h.batch"
    target/release/crosslink-engine flat prove "ref/h$h.batch" "ref/h$h.proof"
done
```

Put the reference directory, `bench-full-pairs.py`, `bench_resources.py`
and the two executables named `base` and `tuned` on the board. Use a
fresh directory on tmpfs with enough free memory for a proof. The Pi
runner uses Python 3.9+, `taskset`, `vcgencmd` and Linux sysfs.

```sh
python3 bench-full-pairs.py merge ref merge.csv base tuned --pi-cpus 0,2 --trials 10
python3 bench-full-pairs.py flat ref flat.csv base tuned --pi-cpus 0,2 --trials 10
```

On the Mac, only the statements, signed batches and digest manifest
are needed for the flat run. Build with the existing Apple M1 target
configuration, copy the two binaries as above, then run the following.

```sh
python3 bench-full-pairs.py flat ref flat.csv base tuned --trials 12
```
