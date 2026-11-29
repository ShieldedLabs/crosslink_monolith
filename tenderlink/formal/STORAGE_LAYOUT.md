# D28 durable storage layout and fail-closed source slices

This package checks the **production x86_64 machine-width layout arithmetic**,
not a whole-engine refinement, physical durability, codec correctness, checksum
security, or end-to-end signing theorem. It copies complete unchanged methods
from production into a small standalone Kani input. No production source, shared
Cargo manifest, database, key, node, peer or network service is changed or used.

**Final result: PASS, 7/7 harnesses, zero failures, 1,852 checks**, in a coherent
62-second run with default checking categories enabled. All 55 user-written
semantic assertions are SUCCESS; four unreachable checks are confined to a
standard-library panic-formatting helper. The four extraction self-tests pass.
The exact final evidence is `results/storage-layout-proofs.log` and the generated
source/hash manifest below; intermediate runs are explicitly separated.

## Source correspondence

Run `python3 tenderlink/formal/storage_layout.py` from the repository root.
`results/storage-layout-generated.rs` is the exact retained generated program;
`results/storage-layout-extraction.json` pins the driver, template, full source
files, and each copied block's SHA-256 and source line range.

The copied blocks are:

* `src/d28/durable.rs:85–87`: the complete `SCALAR_BYTES`, `MEMBER_BYTES`, and
  `OPTIONAL_VOTE_BYTES` constant declarations, including unchanged literal values;
* `durable.rs:91–94`: `Limits` with the production `usize` fields;
* `durable.rs:97–118,125–134`: complete `image_size` and `image_regions`;
* `durable.rs:902–906,908–910`: complete `BodyCache` and `needs_update`;
* `durable.rs:217–234`: complete `ready` and `mutation_result`;
* `durable.rs:285–325`: complete `flush` and `flush_publication`;
* `src/d28.rs:82–90`: the complete actual seven-variant `Error` enum.

Attributes enabling equality and symbolic generation are template glue; no
method body or arithmetic expression is rewritten. The independent assertions
use widened `u128` arithmetic and literal format values (4096, 40, 119), not
substituted implementations of the subject. The widest mathematical expression
fits comfortably in `u128` for every x86_64 `usize` input. Each arithmetic harness
also asserts that `usize::BITS == 64`; this is not a portable 32-bit result.

Four extraction self-tests check exact body/line copying and hashes, deterministic
generation, missing/duplicate/unbalanced source markers, and missing/duplicate/
unexpanded template tokens. The reviewed brace-balanced extractor is trusted;
it is not a general Rust lexer. Kani 0.68.0, its Rust translation, CBMC 6.11.0,
the official Rust toolchain/standard library, and the extraction/glue are trusted.

## Domains and obligations

The format's **fixed four physical regions and three body slots are actual
storage-format constants**, not sampled node/roster arrays. No image-sized buffer
is allocated by the layout proofs; member count and body bounds remain symbolic
full-width integers, including invalid inputs.

| Harness | Domain and checked obligation |
|---|---|
| `image_size_exact_all_usize` | Every pair of x86_64 `usize` bounds. Success iff members are nonzero and fit `u32`, body bound is nonzero and fits `u64`, and mathematical `4096 + 556*members + 3*body <= isize::MAX`. Success returns exactly that value; every rejection is `Config`. Checked intermediate overflows remain enabled. |
| `image_regions_exact_all_usize` | Every pair of `usize` bounds, without an acceptance assumption. Regions succeed iff the same mathematical predicate holds. On success all four ranges are nonempty, in bounds, ordered and adjacent, start at zero, end at the exact image size, have exact metadata length `4096+556*members`, and three equal body lengths/offsets. Invalid inputs return `Config` without panic. Unwind 5 for four fixed regions. |
| `reachable_layout_boundaries` | Every admitted nonzero `u32` member count has an unconditionally accepted maximal body bound `floor((isize::MAX-metadata)/3)`; the next body bound is unconditionally rejected. Minimum layout, zero bounds, first above-`u32` member count, and `usize::MAX` bounds are also checked without result assumptions. |
| `body_cache_predicate_all_usize` | Every old/new `usize` length and both canonical/dirty flags. Reuse iff canonical, clean, and equal length; same-length explicit dirt and noncanonical images require update. Digest bytes are irrelevant to this predicate and set to zero. |
| `poison_monotone_and_error_mapping` | Both initial poison states and two arbitrary `Result<(), Error>` values covering all seven errors. Each error maps to `Storage` and sets poison; success never clears poison; `ready` rejects poisoned continuation. This does not prove that every production caller invokes these guards. |
| `flush_control_and_snapshot_fixed_layout` | Reduced-interface control check with fixed valid deployment bounds `(max_members,max_body)=(1,1)`, arbitrary flags, full-width cache/body lengths, arbitrary cache dirt, and independent encoder/backend errors. Checks pre-encode body-region selection, exact bounded ordered region list, metadata inclusion, no work when clean/poisoned, replacement only after successful encoding, poison/error mapping, and dirt clearing only after success. This extra control check is not an all-limits flush theorem; the first two harnesses independently cover every layout input. |
| `reachable_flush_success_and_each_failure` | Reduced-interface success, encoder failure, and backend failure are selected before executing the source. All seven error variants are included. Checks exact encode/replacement counts, noncanonical all-four selection, dirt flags, poison, and a no-work clean/poisoned continuation. |

## Reduced flush interfaces: explicit external premises

The flush harnesses retain the actual control bodies and the actual layout/cache/
guard methods, but **do not run the actual codec or backend**. The reduced store
keeps only the fields those methods access. Memory bodies expose arbitrary
`usize` lengths, not allocated byte vectors. The image is a one-byte opaque token;
no claim is made that it has the physical layout or carries valid encoded data.

The mock encoder counts invocation, changes cache canonical/dirty/length fields,
and returns an independently supplied optional error. It deliberately changes the
cache even on error: source poisoning must be derived, not supplied as a premise
or justified by assumed rollback. On success this cache-change model lets the
proof distinguish the source's pre-encode snapshot from an incorrect post-encode
selection. The mock backend records the exact supplied range list and returns
its independently supplied optional error. It neither models nor constrains
external durable bytes. In particular old/new durable images on replacement
error, atomicity, torn sectors, apply-then-error behavior and recovery remain
backend contracts, **not results of this proof**. Metrics are inert typed glue.

No premise assumes poisoning, success, error classification, region selection,
cache rollback, backend rollback, or the expected result. The only `assume` is a
finite 0..=2 failure-stage selector in the specialized flush reachability harness.

`needs_update` correctness is **not proof of all cache invalidation sites**:
actual staging, mutation entry points, body copying, hashing, encoding/decoding,
and generation/recovery invariants are outside this package. Similarly the guard
result is not a theorem that every public engine path handles every error.

## Reproduce without installation or global configuration changes

Use the existing official Kani/toolchain and provenance pinned by
`results/machine-arithmetic-tool-provenance.json`. From this repository root:

```sh
python3 tenderlink/formal/storage_layout.py --self-test
TC=/var/tmp/d28-rust-arithmetic-20261129/tenderlink/formal/results/machine-arithmetic-toolchain
PRIVATE="$PWD/tenderlink/formal/results/storage-layout-private"
mkdir -p "$PRIVATE/tmp" "$PRIVATE/cargo"
export RUSTUP_HOME="$TC/rustup" CARGO_HOME="$PRIVATE/cargo" TMPDIR="$PRIVATE/tmp"
export LD_LIBRARY_PATH="$TC/rustup/toolchains/nightly-2026-08-21-x86_64-unknown-linux-gnu/lib"
export PATH="$TC/kani-0.68.0/bin:$PATH"
ulimit -v 4194304
timeout 600 flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock \
  python3 tenderlink/formal/storage_layout.py \
  --kani "$TC/kani-0.68.0/bin/kani-driver"
```

The default regular output retains every check and uses one proof worker; terse
output uses at most two. Each harness has a 240-second timeout. The outer command
is capped at 600 seconds and each process at 4 GiB virtual memory. The driver
copies the retained generated source byte-for-byte into a private build directory,
checks its hash, and invokes Kani there so compiler objects do not enter evidence
paths. Use `--harness NAME` to select one exact harness. No checking category is
disabled: memory safety, overflow, assertion reachability and unwinding all remain
enabled. Unwinding assertions must pass; an incomplete/timeout result is not PASS.

## Observed core results

The initial coherent core run completed **5/5 harnesses, zero failures** in 38
seconds under the resource cap. Its complete regular output is retained in
`results/storage-layout-proofs-core.log`: 100 poison checks, 15 cache checks,
141 boundary checks, 129 region checks (one unreachable), and 54 size checks. The first command in
`storage-layout-proofs-initial.log` was a CLI-only non-pass: Kani does not permit
`-j 2` with regular output. The driver was corrected to use one worker with
regular output, without disabling any proof checks.

The core region harness reports one unreachable check in standard-library
`std::fmt::Arguments::from_str` (panic-message formatting for an impossible
`image_size(...).unwrap()` error after successful `image_regions`). This is not
a semantic theorem assertion. All user-written semantic assertions in the core
run are SUCCESS; the witness harness reaches its accepted/rejected boundary
assertions without any outcome assumptions.

### Retained optional-flush non-pass and scope reduction

`results/storage-layout-flush-initial.log` records an attempted general flush
control harness with every `usize` limit as well as arbitrary flags/cache/error
states. It **timed out at 240 seconds** (243-second outer command), with no
completed proof result. This is not counted as a pass or an implementation
counterexample. Rather than raising the resource budget or disabling any check,
the extra control harness was narrowed to the explicit valid `(1,1)` layout.
The all-`usize` layout theorems remain unchanged. Full-width cache/body lengths,
all flag combinations, and independent errors remain symbolic in this optional
control harness; no result or poisoning outcome was assumed.

`results/storage-layout-flush-fixed-layout.log` records the narrowed check's
successful 756-check run (9.1 seconds in CBMC). Its two unreachable checks are
standard-library helpers: allocation-layout arithmetic for the inert metrics
box, and panic formatting for the unreachable `image_regions(...).unwrap()`
error on the fixed valid layout. All semantic assertions are SUCCESS. The
subsequent `storage-layout-flush-no-allocation.log` records 671 checks, zero
failures, after replacing that unnecessary box with a borrowed static inert
metrics sentinel. The final template allocates no heap. This leaves only the
standard-library panic-formatting check unreachable in that control harness.
The complete intermediate seven-harness run with boxed metrics is retained as
`storage-layout-proofs-box-metrics.log`; it is development evidence, not the pin
for the final generated program.

## Final coherent run and integrity pins

`results/storage-layout-proofs.log` records **7/7 PASS, zero failures**, 62-second
outer runtime. Per-harness checks (including every default checking category):

| Harness | Checks | Unreachable |
|---|---:|---:|
| `reachable_flush_success_and_each_failure` | 614 | 1 |
| `flush_control_and_snapshot_fixed_layout` | 671 | 1 |
| `poison_monotone_and_error_mapping` | 228 | 1 |
| `body_cache_predicate_all_usize` | 15 | 0 |
| `reachable_layout_boundaries` | 141 | 0 |
| `image_regions_exact_all_usize` | 129 | 1 |
| `image_size_exact_all_usize` | 54 | 0 |
| **Total** | **1,852** | **4** |

All four unreachable checks are the same standard-library
`std::fmt::Arguments::from_str` overflow check on panic-message formatting paths.
They occur in the two flush harnesses, poison harness and regions harness; none
is a user-written semantic assertion or a disabled checking category. In the
region/control harnesses the relevant fallible unwraps follow proved successful
layout calls; in the poison/reachability fixtures finite array construction and
indexing have no panic path. The impossible panic-formatting helper is not a
premise establishing any outcome. Every semantic theorem assertion is SUCCESS,
not unreachable; the extracted status audit is retained in
`results/storage-layout-semantic-assertions.log` (55 assertions, zero non-SUCCESS).
The general control harness independently covers both absent and present inert
metrics, while the specialized failure witness has no attached metrics.

Final source SHA-256 pins:

* `src/d28/durable.rs`:
  `ddb69c8fc64914668d4fa89dcf9ee1cbcf5b62911ec93bf2e89b8e8ed8d70aa3`;
* `src/d28.rs`:
  `6f4327316b86f5080aa06d1d97b037a99550f527995abb8b834f632145cc276c`;
* final `results/storage-layout-generated.rs`:
  `b386eaa25b98efef64d062036b96594242172598344a140829efac5e16879458`.

`results/storage-layout-SHA256SUMS` pins this package, full retained proof output,
source files and reused official-toolchain provenance. Observed tool versions
and installed verifier binary hashes are in
`results/storage-layout-tool-environment.log`. The result closes the explicit
layout/guard/control obligations above, not actual codec/backend durability,
whole-store cache invalidation, recovery provenance or whole-engine safety.
