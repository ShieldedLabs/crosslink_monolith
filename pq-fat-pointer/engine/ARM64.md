# Apple Silicon prover measurements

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
within a run. These numbers do not predict full-size or dedicated M4 times.

The main gain came from CPU selection. macOS reported PMULL, AES and SHA3
support even though automatic compiler detection omitted them. With
the Apple target held fixed, the transpose improved the median 16-byte
BitFold kernel from 651 to 488 ns per 64 rows. Warm 64-signature proofs
took 459.30 versus 463.45 ms, with a median paired change of +0.2%.
Merge medians were 633.29 versus 627.60 ms. The kernel improvement
does not establish an end-to-end speedup by itself.

## Raw measurements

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

## What changed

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

## Measurement method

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

## Run a local comparison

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
