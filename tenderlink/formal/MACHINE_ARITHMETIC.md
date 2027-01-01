# Production-width source-slice verification

This package addresses the machine-integer boundary that Quint's mathematical
integers do not establish. It invokes **Kani 0.68.0 / CBMC 6.11.0** on narrow,
source-extracted Rust methods with the production `u64`, `u32`, `i32`, and
`[u8; 32]` types. These are symbolic bitvector checks, not sampled or enumerated
small integer tables. No production code or shared Cargo manifest is edited.

This is **not a whole-crate Rust refinement theorem**, nor a proof of signature
security, persistence, application validity, transport, or arbitrary-roster
engine behavior. It is a machine-checked result about explicitly isolated Rust
slices plus the premises below. Kani, its Rust translation, CBMC, the official
Rust standard library/toolchain, and the extraction/glue are trusted.

## Source correspondence and extraction

Run `python3 tenderlink/formal/machine_arithmetic.py` from the repository root.
It reads the production files, checks that extraction markers are unique, and
creates `results/machine-arithmetic-generated.rs` and
`results/machine-arithmetic-extraction.json`. The latter records full source
hashes, source line locations, extracted block hashes, constructor-prefix hash,
template hashes, and the generated Rust hash. The generated source is retained
so the exact program submitted to Kani can be reviewed. Four extraction-integrity
unit tests (exact body copying, deterministic hashes, and fail-closed missing/
duplicate markers) pass with `python3 tenderlink/formal/machine_arithmetic_test.py`;
their output is `results/machine-arithmetic-extraction-tests.log`.

Unmodified arithmetic/encoding bodies are extracted from:

* `src/engine.rs:116–144`: complete `Config::build` validation and checked-total
  prefix. The hashing/config-construction suffix is replaced with construction
  of a reduced `Config` carrying members, total, and crosslink mode.
* `src/engine.rs:195–204,223–227`: round/id validity and strict quorum/witness.
* `src/engine.rs:60–68`: checked timeout multiplication and addition.
* `src/engine/core.rs:9–48`: `group_valid_with_outer`, including duplicate detection
  and the unchecked weight addition. `Votes`/`Group` and the actual iterator
  implementation at `src/engine.rs:421–461` are also extracted.
* `src/engine/chain.rs:15–35`: maximum round and the entire chain vote-byte boundary.
* `librustzcash/zcash_primitives/src/bft.rs:1372–1402`: actual 76-byte vote
  serialization and deserialization, including the high PRECOMMIT bit.
* `src/engine/core.rs:380,738,472`: the exact checked round and generation increment
  expressions; these are placed in minimal `Result` wrappers.
* `src/engine/core.rs:644–662,672–715`: actual PV-choice closure and PC/polka branch.
  The header's strict older-round predicate is extracted from `engine.rs:392`.

`machine_arithmetic_harness.rs` and `machine_arithmetic_guards.rs` are templates,
not standalone crates. The driver inserts the source slices without changing
their arithmetic. Wider `u128` expressions appear only in proof assertions or
premises, never as replacements for the checked production operations.

### Explicit glue and premises

* Key decoding accepts every key in the constructor stub. This is a permissive
  overapproximation: positivity, distinct-key checks, checked accumulation and
  checked multiplication remain the original Rust. Hashing and signature
  verification are outside the theorem.
* `Config` contains the actual member vector, total and mode, but not hashes,
  timeouts or other fields irrelevant to these methods. Constructor tests use
  four fixed distinct public keys, valid timeout ordering, positive size/rho,
  and arbitrary full-width weights. They do not prove every constructor field.
* The group test's signature verifier accepts every in-range member. The
  verified-outer shortcut is **not** used. It tests a `Row` certificate with
  current PV content, four members, group length `1..4`, and both actual Dense
  and Rows iterators (Rows entries are all present). Membership and the
  already-proved safe-total invariant are supplied. Duplicate signer sequences
  remain arbitrary. This is not arbitrary-roster/group-kind refinement.
* The unique-subset arithmetic step assumes `accumulated <= total` and
  `next <= total - accumulated`. It proves the full-width induction step, not
  the implementation's global membership/unique-column invariant. The latter
  remains a separate correspondence obligation for other row/jump sums.
* Chain-boundary tests use one actual member, signer 0 and fixed public key;
  round, height, kind and optional ID remain symbolic. The standalone actual
  codec roundtrip independently quantifies over every public-key/value byte.
  No blake3 collision-resistance or native tenderlink hashed-tail injectivity is proved.
* PV assumes the accepted slot/header is for the current round, its claimed
  valid round is older (the actual header predicate), and `justified` for a
  supplied valid round implies a genuine polka at that round. Under these
  premises a nonnil choice implies the kernel `mayPV` lock/witness predicate.
  The witness is the header's valid round, not a bounded evidence-bit mask.
* PC's row weight is an arbitrary `u64` supplied by a mock; if its actual strict
  quorum guard succeeds, a genuine matching current-round polka is assumed.
  `commit`, staging and materialization only expose the selected semantic vote.
  They do not establish durability or signature provenance. A newly emitted
  nonnil PC must have a valid body, current polka and matching current lock;
  late VC updates while already in Precommit do not emit or relock.
* Checked generation/round wrappers prove integer failure and no wrap, not
  transaction rollback of prior body writes or storage atomicity. The generation
  assignment itself leaves its input unchanged on `Exhausted`; production works
  on a cloned descriptor before committing it.

## Exact domains and results

**PASS: 13/13 harnesses, zero failures**, in the final coherent 109-second run.
Re-run for #521 on 2026-12-11 (macOS arm64, Kani 0.68.0, 45 s): 13/13, zero
failures, against the two-answer source. `Status` is Valid/Invalid and the
PV-choice harness takes an arbitrary `asking` value. The harness shim also
follows dev's `TFCHash`/`BftHeight64` vote types, which had already stopped
the previous generated file from compiling.
The retained final Kani log is `results/machine-arithmetic-proofs.log`; the four
extraction-integrity tests also pass. These are source-slice proofs with exactly
the finite structural bounds and interface premises below, not whole-node safety.
Result reporting is based on completed Kani output, including default overflow,
memory-safety, assertion-reachability and unwinding checks. No checking category
is disabled. A bounded loop annotation is sufficient only when its unwinding
assertions also pass.

| Harness | Domain / assertion |
|---|---|
| `quorum_and_witness_all_u64` | Every `u64` total with `3*total` fitting and every `u64` input weight; Rust guards equal widened strict predicates, including short-circuit rejection above total. |
| `constructor_four_members_all_u64` | Every four-member `u64` weight vector; constructor-prefix acceptance iff positive weights and mathematical `3*sum <= u64::MAX`, exact total. Unwind 6. |
| `unique_subset_inductive_step_all_u64` | Every safe total, accumulated subset weight and next fresh weight satisfying the remaining-weight premise; unchecked `+=` is exact and bounded by total. |
| `round_guard_all_u64` | Every `u64` round and both modes; chain acceptance iff round fits 31 bits, and accepted conversion to `i32` is lossless. |
| `chain_codec_roundtrip_all_bits` | Every 31-bit round, kind bit, 256-bit key/value and 64-bit height; actual decoder(encoder(v)) equals v. Unwind 33. Hence encoder injectivity on that admitted domain. |
| `chain_round_kind_injective` | Every pair of 31-bit rounds and two kind bits; actual encoded bytes equal iff both fields equal. Unwind 77. |
| `chain_admitted_vote_exact_fields` | Every `u64` round/height, both PV/PC and every optional 256-bit ID; actual boundary accepts iff round <= maximum and ID is not Some(zero); decoded fields preserved. Unwind 33. |
| `chain_nil_distinct_from_every_admitted_nonnil` | Every admitted round, PV/PC and nonzero 256-bit ID; None and Some(id) have distinct actual signed bytes. Some(zero) is excluded by the actual guard. Unwind 77. |
| `checked_round_generation_step_all_u64` | Every `u64` counter; checked increments fail exactly at maximum, succeed monotonically without wrap, and chain maximum+1 is rejected. |
| `timeout_all_u64` | Every base, increment and round in `u64`; actual propose timeout, which stops growing at round 40, succeeds iff the widened mathematical result fits and returns that exact result. |
| `group_duplicate_guard_no_weight_wrap_four_members` | Four arbitrary full-width positive weights with safe total; arbitrary in-range signer sequences, length 1..4; actual duplicate guard rejects repetition before unchecked summation can overflow. Both concrete iterator variants. Unwind 6. |
| `vote_guard_boundary::pv_choice_implies_kernel_may_pv_all_u64` | Arbitrary optional `u64` lock/valid rounds, current `u64` round, 256-bit IDs, all statuses/flags and absent/present slot, under explicit header/provenance premises. Unwind 33. |
| `vote_guard_boundary::pc_emission_implies_current_polka_and_lock_all_u64` | Arbitrary `u64` current/lock/valid rounds, weights and safe total, 256-bit IDs, all five steps/statuses, validator/observer; current-polka/lock obligation and no second late PC. Checked control-loop unwind 3; assertion-only ID equality is an explicit 32-byte conjunction. |

## Reproduce with a worktree-local official toolchain

The exact release URL/digest and observed versions are retained in
`results/machine-arithmetic-tool-provenance.json`. The binary archive and Rust
installation are deliberately **not committed**. Existing `rustup`, Python 3,
`curl`, `tar`, and `flock` are required for these commands. They install no global
packages and modify no shared toolchain default/configuration.

```sh
# From repository root. Keep downloads/build artifacts out of commits.
TC="$PWD/tenderlink/formal/results/machine-arithmetic-toolchain"
mkdir -p "$TC"
curl --fail --location --output "$TC/kani-0.68.0.tar.gz" \
  https://github.com/model-checking/kani/releases/download/kani-0.68.0/kani-0.68.0-x86_64-unknown-linux-gnu.tar.gz
printf '%s  %s\n' \
  32e2b484d73ede0bbf64a2cf0879c4259422497d8aec4ee67d448de9ae7843d3 \
  "$TC/kani-0.68.0.tar.gz" | sha256sum -c -
tar -xzf "$TC/kani-0.68.0.tar.gz" -C "$TC"
export RUSTUP_HOME="$TC/rustup" CARGO_HOME="$TC/cargo"
rustup toolchain install nightly-2026-08-21 --profile minimal \
  --component rust-src --no-self-update
export LD_LIBRARY_PATH="$TC/rustup/toolchains/nightly-2026-08-21-x86_64-unknown-linux-gnu/lib"
export PATH="$TC/kani-0.68.0/bin:$PATH"
# Each individual proof has a 240-second timeout, <=2 workers.
# On this shared host, retain the resource admission lock and outer 600s limit:
timeout 600 flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock \
  python3 tenderlink/formal/machine_arithmetic.py \
    --kani "$TC/kani-0.68.0/bin/kani-driver"
```

Use `--harness NAME` for one exact fully qualified harness. Extraction alone has
no download/toolchain dependency. Kani's standard-library build warnings about
unsupported `caller_location`/foreign functions remain visible; Kani reports a
failure if any unsupported construct is reachable, rather than assuming its
behavior. Successful reports below are not counts of warnings suppressed.

## Retained non-passes and recovery

* `machine-arithmetic-smoke.log`: first driver attempt could not locate the
  pinned Rust shared library. Fixed the **local process** `LD_LIBRARY_PATH`.
* `machine-arithmetic-smoke-retry.log`: standalone default edition lacked
  `TryFrom` in scope. Added explicit standard-library trait imports to the glue.
* `machine-arithmetic-smoke-final.log`: driver could not locate bundled
  `goto-cc`. Fixed the **local process** `PATH`.
* `machine-arithmetic-smoke-complete.log`: successful initial full-width quorum
  check after those setup repairs.
* `machine-arithmetic-proofs-initial.log`: 8/10 initial harnesses passed; two
  whole-array comparisons failed **unwinding assertions** in builtin `memcmp`
  because unwind 33 was too small for 76 bytes. These are insufficient harness
  bounds, not implementation counterexamples. Raising only those bounds to 77
  made both pass; unwinding checks were never disabled.
* `machine-arithmetic-group-timeout.log`: original group proof did not finish
  within 240 seconds; 10 other harnesses passed. This is not a group proof.
  The retry supplies the established Config/membership invariants directly
  and uses unwind 6 instead of 10; its scope is stated in the table above.
* `machine-arithmetic-pc-timeout.log`: 12/13 harnesses passed, including the
  refined group proof (1,310 checks, 67.9 seconds) and all-u64 PV implication
  (304 checks, 2.0 seconds), but the initial PC wrapper timed out at 240 seconds.
  The PC retry reduces its actual control-loop unwind to 3, keeping unwinding
  assertions enabled. Assertion-only ID comparisons use an explicit conjunction
  over all 32 bytes rather than forcing a global memcmp unwind of 33. The
  extracted PC branch is unchanged. `machine-arithmetic-pc-retry.log` records
  its successful retry: 0/578 failed checks, 31.5 seconds, unwinding assertions
  enabled. This was harness-size recovery, not removal of a failed property.

No timeout, unsupported reachable construct, unwinding failure or unfinished
check is reported as a pass. No network peers, deployed services, node test
suites or attack payloads are used by these proof harnesses.
