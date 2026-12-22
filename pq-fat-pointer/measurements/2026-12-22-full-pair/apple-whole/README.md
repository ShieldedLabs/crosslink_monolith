# Apple CPU experiment for the full 2-to-1 parent

This offline experiment measures the parent of two already-proved, ordered
1,024-signer v5 children. It excludes child generation. Both comparisons
keep the same transcript, wire format, verifier and proof profile. Metal is
disabled. No Apple speed result is implied by this package.

## Local run

Use an idle native arm64 Mac with SME2, SME_BI32I32, SHA3 and 64-byte
streaming vectors. Plug it in and disable Low Power Mode. Use the same power
and temperature conditions across runs. The scripts require Bash, Git, tar,
patch, shasum, Python 3.10+, Xcode command line tools and a native Rust
toolchain with the dependencies already cached. The checkout must include
the local leanVM Git repository at `engine/upstream` with commit
`029b584a0d74aa62dd1868b7aabda2a5ed406f16`. No network fetch is needed.

Use a clean, committed source revision. The harness exports the committed
`pq-fat-pointer` tree from HEAD, ignoring working-tree changes, and checks
upstream and source hashes before modifying that isolated copy. The source
pins were checked against `bb50c753c2d27289925ccbee6b45f53b02d06607`.
Provide the four digest-pinned files `h10.public`, `h10.v5`, `h11.public` and
`h11.v5` from the output directory of `verification/compact/v5/cases/native.sh`.
Copying those four files from a verified fixture set suffices.

From this directory, choose new absolute output directories on a volume with
space for the build products. Each command creates a separate disposable
source and target tree.

```bash
pq=/absolute/path/to/crosslink_monolith/pq-fat-pointer
fixtures=/absolute/path/to/v5/output
bash run.sh "$pq" "$fixtures" /tmp/apple-layout-run --pairs 20 --threads 6
bash run.sh "$pq" "$fixtures" /tmp/apple-tile-run --tile256 --pairs 20 --threads 6
```

The first run compares compact 49-word rows with a 48-word body and one
separate lead word. Both keep 784 MiB of encoded words. The split path
constructs the seven leading zeros only for hashing and opening. It requires
Apple arm64 with AES, Whole retention, 49 lanes, log domain 21, log inverse
rate 1, tier 0 and an unavailable GPU.

The optional second run isolates the effect of changing **only the split
tile** from 128 to 256 rows. For this domain it halves the callback count,
from 16,384 to 8,192, while increasing the per-worker tile from 56 to 112 KiB.
The 128 parent hashes of the first tree level now cover 8 KiB, the streaming
SVE threshold. Contention may still select NEON. Compare against compact
directly before adopting a change if the first run failed to improve.

## Optional profile-guided training

The default compares plain releases. To compare two profile-guided
releases, add `--pgo` to either command. Supply four additional fixture
files, `s8.public`, `s8.v5`, `sparse.public` and `sparse.v5`. Install
`llvm-tools-preview` for the active Rust compiler in advance. Choose a
new absolute output path without spaces or colons and allow room for two
additional Cargo build trees.

```bash
bash run.sh "$pq" "$fixtures" /tmp/apple-pgo --pgo --pairs 20 --threads 6
bash run.sh "$pq" "$fixtures" /tmp/apple-tile-pgo --pgo --tile256 --pairs 20 --threads 6
```

`train.sh` checks the pinned
[`profile-pair.sh`](../../../verification/recursion/full/profile-pair.sh)
recipe archived from the same revision. Setup runs once before any layout
changes. Each training copy replaces only that recipe's setup call with
a check of the selected layout's source hashes. All original upstream,
compiler, fixture and sparse-parent checks remain active.

Each layout gets its own raw profiles, merged profile and final build.
Training uses six threads, tier zero and the same four ordered pairs
`h11 h10`, `h10 h10`, `h11 h11` and `s8 sparse`. Only the **order**
`h10 h11` is held out. Both large inputs appear in training. Each training
parent must pass verification by the instrumented build and an independent
plain compact reader built before either layout patch. The two sets of
training parents must agree byte for byte. The `--threads` option controls
benchmark runs only. The matrix controls remain plain diagnostic releases.

Inspect `reference-pgo/` and `candidate-pgo/` for the training logs,
profiles, parent bytes and compiler versions. The `pgo` section in
`apple-whole.json` records model, profile, independent reader and training
parent hashes. Only the separately trained release binaries enter timing.

## Required evidence

* The native tests exercise SME2, its portable fallback, the ignored streaming
  hash test, NEON XAR, the complete lead transform at log domain 21 and an
  independent interleaved encoding at log domains 12, 13, 15 and 17. Check
  callback widths, every padded word, compact Merkle roots and repeated
  openings in both retention modes. The script restores the source hashes.
* Separate diagnostic binaries record completed operations after the local
  vector-length guard. Require 472 hash, 8 signer and 1,568 ring matrix calls,
  zero unexpected or portable calls, correct retained buffers, callback width
  and the base NTT span. A fresh `CROSSLINK_NO_SME=1` control requires zero
  matrix calls and completed NEON hashes. Tier 1 must avoid the new split.
* Uninstrumented release binaries retain stage and dispatch logging. A
  preflight pair precedes alternating fresh-process trials. The first pair
  of each group must reject reversed statements. Each candidate is verified
  by both builds in separate processes. All parent files must match each
  other byte for byte and the pinned 309,580-byte digest. The ordered public
  inputs add 476 bytes. Darwin checks peak RSS of measured processes against
  8 GiB with wait4. It imposes no address-space limit.
* Inspect `apple-whole.json`, `host.txt`, `timed/host.json` and individual
  `prove.log`, `verify.log`, `reference_verify.log` and `trial.json` files.
  Times are seconds except the single diagnostic base NTT spans in ms. RSS
  is KiB. Negative paired percentages mean lower cost. Use the paired prove
  and verify medians, wins, RSS and repeated measurements before deciding.
  A completion marker is stronger than a feature probe. Neither diagnostic
  nor timing evidence proves instruction semantics or formal correspondence.

The six Python parser tests can also run on a non-Apple host using
`python3 -B test_measure.py`. They use synthetic records only.
