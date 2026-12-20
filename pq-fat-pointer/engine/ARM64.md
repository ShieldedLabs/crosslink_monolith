# ARM64 prover measurements

**Historical results.** See the [BLAKE3-only engine](BLAKE3.md) for current
full-size results, methodology and commands. The timing and proof-format
details below refer to earlier builds.

See the [paired ARM64 runs](ARM64-PAIRED.md) for the comparison of
`ed24bb3f` and `26086f97` on a physical Raspberry Pi 5 and on one virtual
M1. The measurements below cover the initial Apple CPU and NEON changes.

## 1,024 BLINCS-128 signatures and 2-to-1 recursion

Neither virtual M1 met the five-second target. Across the two machines
the fastest fresh flat proof took **5.236 s** to prove and **5.266 s**
through process exit. The fastest warm proof took **5.049 s** to prove.
All ten fresh x64 control runs finished within five seconds, including I/O.

Both GitHub runners reported an Apple M1 (Virtual), 3 vCPUs, 7 GiB and
macOS 15.8.3. The control used 16 vCPUs on the i7-13700HX Linux laptop
VM. Each row gives medians of ten fresh and ten warm samples on one
machine. Wall and separate verification refer to fresh runs. Memory is
maximum RSS, given for fresh and resident processes respectively.

| Machine | Flat prove | Fresh wall | Warm prove | Separate verify | Peak GiB, fresh / resident |
|---|---:|---:|---:|---:|---:|
| [M1 job 1](measurements/arm64/full-mac1-flat.csv) | 15.571 s | 15.658 s | 13.040 s | 24.00 ms | 4.19 / 4.30 |
| [M1 job 2](measurements/arm64/full-mac2-flat.csv) | 7.707 s | 7.746 s | 5.473 s | 13.04 ms | 4.19 / 4.30 |
| [x64 control](measurements/arm64/full-x64-flat.csv) | 2.301 s | 2.348 s | 2.069 s | 14.68 ms | 4.32 / 4.44 |

| Machine | Merge prove | Fresh wall | Warm prove | Separate verify | Peak MiB, fresh / resident |
|---|---:|---:|---:|---:|---:|
| [M1 job 1](measurements/arm64/full-mac1-merge.csv) | 814 ms | 958 ms | 686 ms | 39.37 ms | 547 / 583 |
| [M1 job 2](measurements/arm64/full-mac2-merge.csv) | 586 ms | 669 ms | 585 ms | 26.74 ms | 543 / 579 |
| [x64 control](measurements/arm64/full-x64-merge.csv) | 346 ms | 430 ms | 301 ms | 20.35 ms | 734 / 749 |

The two flat proofs were 446,032 and 445,744 bytes. The recursive
certificate was 520,922 bytes in height order and 521,818 bytes in
reverse order. Every output verified in a separate process. The
[inputs and proofs](measurements/arm64/full.sha256) matched across
architectures. The x64 verifier independently accepted the downloaded
certificates and rejected substituted heights and reversed statements.
The original signed batches passed native signature verification on x64.

### Why the individual runs matter

Fresh proving times ranged from 8.54 to 27.82 s on job 1 and 5.24 to
12.16 s on job 2. The hash stage varied most. Each runner had five
fresh runs with fewer than 500,000 page reclaims and five with more.
Median hash time in the two groups was 4.37 vs 12.79 s on job 1 and
2.57 vs 6.94 s on job 2. This split was observed after the runs.
[Job 1](measurements/arm64/full-mac1-host.txt) reported system swap
usage rising from zero to 110.69 MiB. [Job 2](measurements/arm64/full-mac2-host.txt)
reported zero at both snapshots. These observations suggest measuring
memory pressure alongside CPU time on physical hardware. They do not
identify a cause or predict dedicated M4 performance.

### Method and reproduction

The [two macOS jobs](https://github.com/ShieldedLabs/crosslink_monolith/actions/runs/50545818479)
used the prover from `daf60c1e` and the same WHIR profile 1 as the
[Linux reference](../BENCHMARKS.md). Each job generated two votes with
deterministic public test keys. The same 1,024 validators signed each
vote at heights 10 and 11. Each flat proof covers 574,464 BLAKE3 calls.
Signing, compilation, and a separate verification process are excluded
from proving and prover wall times.

Each runner measured five fresh flat processes per height and ten
fresh merges in order 10 then 11. Each merge starts with two complete
proofs already available. It covers 2,048 signatures on two votes.
For each workload, five more processes ran three jobs apiece. Warm
measurements use jobs 2 and 3, ten samples per runner. Consecutive
jobs alternate heights or reverse the order of the two votes. The
first job in each group is recorded separately. Each job starts
a new transcript and produces a new proof.

[Raw CSV files](measurements/arm64/) use the prefix `full-`.
`process_us` measures the prover process through exit, including I/O
and the self-check. `peak_kib` is maximum resident memory. Both fields
cover the entire process and repeat across rows for jobs in the same
process. The warm proving timer is per job. `separate_verify_ms` is
the verification timer in a fresh process, after any setup.
`verify_process_us` includes startup, input reads, setup and exit.
The macOS runner reports peak RSS via BSD time. The Linux control
runs under an 8 GiB virtual address limit.

Run from this directory with Python 3.9 or later and system time
(GNU time on Linux). The destination must be a new directory.
Use `--signatures 8 --passes 1` for a quick test.

```sh
./setup.sh
cargo build --release --locked --bin crosslink-engine
(cd ../statement && cargo build --release --locked --example fixture)
out=$(mktemp -d)
python3 bench-full.py --signatures 1024 --passes 5 "$out/results"
echo "$out/results"
```

## Small-batch CPU and NEON comparison

On GitHub's virtual M1 (macOS 15, 3 vCPUs, 7 GiB, Rust 1.100.1),
the Apple build won all 12 matched pairs for each workload.
The [final comparison](https://github.com/ShieldedLabs/crosslink_monolith/actions/runs/50544015217)
uses the original engine at `605beb67` and the same code with the Apple
target and NEON changes. These are medians from fresh processes.
Speedup divides the two proving medians. Wall includes process startup,
setup and the built-in check. RSS is the largest measured for the new build.

| Workload | Original prove ms | New prove ms | Speedup | New wall ms | Verify ms | Proof bytes | Peak MiB¹ |
|---|---:|---:|---:|---:|---:|---:|---:|
| 8 signatures | 448.80 | 90.50 | 4.96× | 101.07 | 3.92 | 227,880 | 52 |
| 16 signatures | 841.95 | 180.25 | 4.67× | 201.48 | 7.08 | 229,872 | 90 |
| 32 signatures | 1,332.65 | 276.50 | 4.82× | 300.82 | 8.02 | 244,328 | 149 |
| 64 signatures | 2,872.90 | 722.50 | 3.98× | 743.88 | 15.24 | 260,496 | 281 |
| Merge 2 × 8 | 5,904.76 | 753.71 | 7.83× | 817.56 | 10.64 | 303,898 | 540 |

¹ Rounded down to whole MiB. Merge timing excludes child generation.
The hosted machine varied substantially between runs. Compare binaries
within a run. These small tests isolate the CPU and kernel changes.

The main gain came from CPU selection. macOS reported PMULL, AES and SHA3
support even though automatic compiler detection omitted them. With
the Apple target held fixed, the transpose improved the median 16-byte
BitFold kernel from 651 to 488 ns per 64 rows. Warm 64-signature proofs
took 459.30 versus 463.45 ms, with a median paired change of +0.2%.
Merge medians were 633.29 versus 627.60 ms. The kernel improvement
does not establish an end-to-end speedup by itself.

### Raw measurements

The [CSV files](measurements/arm64/) use `mac` for the virtual M1,
`arm` for Linux ARM64 and `x64` for the Linux Intel control.

* [fold](https://github.com/ShieldedLabs/crosslink_monolith/actions/runs/50542926804)
  compares the original engine with enabling BitFold in the ARM64 BLAKE3
  curvature calculation. Suffixes 1 and 3 give jobs per process.
  The Linux ARM64 fresh 64-signature median rose from 359.7 to 385.5 ms.
  The x64 control kept the same algorithm.
* [variants](https://github.com/ShieldedLabs/crosslink_monolith/actions/runs/50543312777)
  compares the original engine with the transpose alone (zip), the
  transpose plus the curvature change (fold), and the transpose plus
  32-byte histogram entries (aligned). Neither additional change showed
  a consistent advantage. Both were dropped.
* [transpose](https://github.com/ShieldedLabs/crosslink_monolith/actions/runs/50543806314)
  isolates the NEON change under automatic CPU detection.
* [apple](https://github.com/ShieldedLabs/crosslink_monolith/actions/runs/50544015217)
  uses the original versus both changes for fresh and parent. For zip
  and zipparent both builds use the Apple target. Micro files measure
  prepared kernels, with a scalar agreement check before timing.

### What changed

The virtual M1 exposed only `neon` to `rustc -C target-cpu=native --print cfg`.
leanVM selects hardware polynomial multiplication (PMULL) at compile time
using Rust's `aes` feature. The engine now selects `apple-m1` on
`aarch64-apple-darwin`. This matches the target features of the default
Apple Silicon Rust target on the tested toolchain and also enables SHA3
instructions. The CPU comparison changes all those features together.
A physical Mac that already detects them may see much less benefit.
Other targets keep `native`. Cargo environment overrides such as
`RUSTFLAGS` still take precedence. Run Cargo from the engine directory.

The [NEON patch](arm-bitfold.patch) transposes byte planes into 64-bit
limbs with vector ZIP instructions. It changes the existing ARM64
implementation of leanVM's BitFold. It preserves the BLAKE3 circuit,
field, proof format and WHIR settings. The local x64 release binaries
before and after the patch had identical `.text` sections.

### Measurement method

Each flat fixture contains real BLINCS-128 signatures from deterministic
public test keys. The recursive test merges two eight-signature proofs
at heights 10 and 11. Inputs are generated before timing. Profile 1 is
used throughout. Each pair alternates which executable starts first.
Fresh measurements launch a new process each time. In three-job runs,
jobs 2 and 3 share a process and are correlated. Process wall time and
RSS in those rows cover the entire group. The prover measures verification
internally for flat proofs. The merge harness also calls the verifier in
a separate process. The harnesses require identical proof bytes.
Linux applies an 8 GiB virtual address limit. macOS reports peak RSS via
`/usr/bin/time -l` and runs without that address limit.

Local QEMU tests cross-checked Linux ARM64 and x64 for 8, 16, 32 and
64 signatures. For each of the four WHIR profiles, both eight-signature
children and the recursive parent matched byte for byte. Both builds
verified each other's parents. QEMU was used only to check correctness.
The 1,024-signature regression check verifies a stored proof.

### Run a local comparison

From this directory on Apple Silicon, use the following to isolate CPU
selection with the same NEON implementation in both binaries. Omit any
existing Rust flag overrides. The fixture keys are public.

```sh
./setup.sh
out=$(mktemp -d)
RUSTFLAGS="-C target-cpu=native" cargo build --release --locked --bin crosslink-engine
cp target/release/crosslink-engine "$out/native"
cargo build --release --locked --bin crosslink-engine --example bench_bitfold
cp target/release/crosslink-engine "$out/apple"
target/release/examples/bench_bitfold
(cd ../statement && cargo build --release --locked --example fixture)
fixture=../statement/target/release/examples/fixture
"$fixture" 64 "$out/64.batch" "$out/64.public" 10
python3 bench-sumcheck.py --passes 12 --resources --reference "$out/native" \
  --engine "$out/apple" "$out/64.batch" > "$out/flat.csv"
for h in 10 11; do
  "$fixture" 8 "$out/$h.batch" "$out/$h.public" "$h"
  "$out/apple" flat prove "$out/$h.batch" "$out/$h.proof"
  "$out/native" flat verify "$out/$h.public" "$out/$h.proof"
done
python3 bench-merge-pairs.py --passes 12 --reference "$out/native" \
  --engine "$out/apple" "$out/10.public" "$out/10.proof" \
  "$out/11.public" "$out/11.proof" > "$out/merge.csv"
echo "$out"
```
