# Verified roster prefix for one flat vote

**Flat only. Recursion is excluded.** This pilot checks roster admission
and returns the exact roster, hint slots and remaining proof. A positive result alone
cannot authorise a vote. The verifier must still bind the roster to the
caller's commitment, check the hints, authenticate the signatures and
verify the remaining certificate.

## What to review

The portable [Rust functions](src/lib.rs) take statement and proof
byte slices. `prefix_len` returns zero on rejection or the exact offset
after the reserved hint slots on success. This offset can equal the proof
length. `admit` returns `None` on rejection or three borrowed slices on
success. Neither function allocates memory or uses external crates. The [test driver](examples/roster.rs) handles file I/O
separately.

| Input | Checked here |
| --- | --- |
| Statement | Exactly 238 bytes. Nonzero little-endian height at offset 64. Top bit of byte 75 set for precommit. Little-endian roster length at 76 in the range 1–1,024. |
| Bitmap | 1,024 bits from byte 78, least significant bit first in each byte. All positions outside the roster are clear. |
| Roster | Each 52-byte row has a 48-byte key and positive little-endian 32-bit stake. Every pair of keys is distinct, including keys of non-signers. |
| Quorum | Three times selected stake strictly exceeds twice total stake. Both totals and products fit in 64 bits. |
| Envelope | At most 1 MiB. The roster and 80 bytes per selected signer must fit. Split at the end of the last hint and at the end of the roster. Preserve every byte from the two prefix regions and the remaining proof. |

The namespace, vote hash, commitment and hint contents play no role in
this decision. The check runs before authentication. It has at most
523,776 key comparisons, each reading at most 48 byte pairs.

### Correspondence

[Charon](https://github.com/AeneasVerif/charon/tree/454586e9b770231e66d2062993e632dfc06463e2)
extracts Rust MIR. [Aeneas](https://github.com/AeneasVerif/aeneas/tree/5a392f4b80a4d0d05abc240eb2a7fa70622a9a35)
translates the result into the checked-in [Lean model](proofs/RustRoster.lean).
The [handwritten proof](proofs/Pilot.lean) establishes a total
postcondition for that model on arbitrary slices. For any proposed byte
count `k`, the [mathematical predicate](proofs/PilotDecoded.lean) holds
exactly when the returned value equals `k` and `k > 0`. Hence rejection
is equivalent to there being no admissible offset. No assumption of a
well-formed roster or an honest prover enters the theorem.

* [Read](proofs/Pilot/Read.lean) handles casts, bounds, byte order and bitmap indices.
* [Header](proofs/Pilot/Header.lean) covers nonzero height and unused bits.
* [Rows](proofs/Pilot/Rows.lean) checks all prior keys and positive stakes.
* [Tally](proofs/Pilot/Tally.lean) relates the loop accumulators to sums over positions and bounds the machine arithmetic.
* [Pilot](proofs/Pilot.lean) composes all paths, including early rejection.
* [PilotBridge](../../formal/PilotBridge.lean) relates the byte predicate to the shared roster contract. [Admission](../Admission.lean) combines the two implementations' correspondence proofs.

The `RustPilot.prefix_len_bounds` theorem additionally proves that a
successful offset is between 132 and 135,168 bytes, lies within the
supplied proof and separates its roster and hint slots from the exact
remaining suffix. These bounds follow from the strict quorum and roster
limit. They apply even to prefixes whose authentication subsequently
fails.

For the return of three slices, `RustPilot.admit_spec` proves that both
`split_at` calls are in range. `Admission.admit_agrees` relates the Rust
model to the independent Lean reader, which removes the roster first.
`Admission.admit_typed` specifies both outcomes. On success, the statement
and roster are exact encodings, the hint length is 80 times the marked
count and concatenating all three regions recovers the input. Rejection
rules out any admissible prefix. `Admission.bad_lengths` isolates the
statement size and proof cap checks on the generated code.

The result uses Aeneas's total `WP.spec`. Its [semantics](https://github.com/AeneasVerif/aeneas/blob/5a392f4b80a4d0d05abc240eb2a7fa70622a9a35/backends/lean/Aeneas/Std/WP.lean)
exclude both failure and divergence. Each loop proof decreases a natural
remaining length. Only the list interface requires explicit premises
that both lengths fit in `usize`. Slices already carry this bound.

### Scope and trust assumptions

The Lean theorems cover `RustRoster.prefix_len`, `RustRoster.admit` and
their helpers in [the generated model](proofs/RustRoster.lean). They
describe the byte values of each region. Address identity, borrow checking
and memory provenance remain outside that model. The source claim concerns
`rust_roster::prefix_len` and `rust_roster::admit` in [src/lib.rs](src/lib.rs). The CLI,
the [production engine](../../engine/src/flat/mod.rs), accelerated paths,
the compiled binary and the rest of the cryptographic protocol carry
separate obligations.

* Aeneas models [unsigned integers](https://github.com/AeneasVerif/aeneas/blob/5a392f4b80a4d0d05abc240eb2a7fa70622a9a35/backends/lean/Aeneas/Std/Scalar/Core.lean)
  with fixed-width bit vectors. Each `usize` has Lean's platform width
  `w = System.Platform.numBits`, either 32 or 64. Each slice length
  must fit in `2^w − 1`. Bytes are 8 bits and both accumulators are 64
  bits. The extraction and test configuration is `x86_64-unknown-linux-gnu`
  with 64-bit `usize`. Applying this result elsewhere requires matching
  the target and model widths and checking extraction for that target.
* The proof assumes valid immutable Rust slice references. Under this
  assumption the contents can be arbitrary. File acquisition, the
  memory needed to hold inputs and hardware resource exhaustion lie
  outside the logical execution model.
* Correspondence with Rust depends on rustc's source-to-MIR translation,
  Charon's MIR-to-LLBC translation, Aeneas's translation including loop
  conversion and its models of indexing, slice splitting, lengths, casts, shifts, checked
  arithmetic and control flow. The [extraction recipe](extract.py) uses
  Rust 2024, overflow checks, the pinned sysroot and no optional features.
  Regeneration checks source/model synchronisation. It cannot establish
  the correctness of those translators or of native code generation.
  The theorem gives no guarantee about a deployed machine-code binary.
* The official Lean kernel checks the proofs. The local declaration
  audit allows only `propext`, `Classical.choice` and `Quot.sound` in
  their transitive axiom dependencies. Reviewers must still check the
  meaning of the definitions and assumptions.

## Review the extraction inputs

The [profile](extraction.toml) records the crate, target, compiler and
translator flags, tool revisions and distribution digests. This profile
is specific to the standalone pilot. It does not describe the production
engine's release build or benchmark flags.

* The check reads the locked Cargo dependency graph and selected features
  for the target. It requires a single library source, no dependencies or
  feature declarations and no build script. With the extraction compiler,
  target and flags, `rustc --emit=dep-info=-` must report only
  `src/lib.rs`. This also detects extra included files and compile-time
  environment dependencies.
* It compares the full `rustc --print cfg` output from the direct invocation
  with the effective Cargo release configuration. It checks for little
  endian, 64-bit pointers, the listed CPU features, enabled overflow
  checks and disabled debug assertions. It checks the release library
  and CLI artifacts for optimisation level 3 and empty feature sets.
  These checks cover source selection and arithmetic settings. They
  do not compare object code or certify every backend option.
* The extraction uses the checked Charon and Aeneas binaries. The full
  check also matches the Lean backend's Git revision and `charon-pin`
  against the profile, checks the pinned Lean toolchain and compares
  `System.Platform.numBits` with the Rust target's pointer width.

## Reproduce on x86-64 Linux

Use Bash 4+, curl, tar, gzip, diff, GNU coreutils, Git, Python 3.11+, a C
compiler and linker, rustup with its Cargo and rustc proxies, and Elan.
The prebuilt tools require a glibc-compatible loader. On NixOS this was
tested with [nix-ld](https://github.com/nix-community/nix-ld) enabled
(`programs.nix-ld.enable = true`) and access to the GCC runtime and zlib
(`stdenv.cc.cc` and `zlib`). A shell containing rustup alone may lack
the loader at `/lib64/ld-linux-x86-64.so.2`. Run from this directory.

```sh
./extract.sh --install
./check.sh --replay-imports
```

The installer fetches the [2026-11-09 distribution](https://github.com/AeneasVerif/aeneas/releases/tag/nightly-2026.11.09-5a392f4)
with a pinned SHA-256 digest and checks all three executable digests.
It installs the matching nightly Rust toolchain of 2026-09-17 into a
private rustup home under `.toolchain`. To reuse these tools across
worktrees, set `ROSTER_TOOL_HOME` to the same absolute path before
installation and checking. Keep the installed path stable. Some NixOS
linker wrappers store absolute paths.

The check regenerates the translation in a temporary directory and
compares every byte. It runs the locked Rust tests with release overflow
checks and builds the example. It checks the Git revisions and tracked
files of the [pinned dependencies](proofs/lake-manifest.json). With
the official Lean 4.35.0 toolchain it rebuilds all local
proofs in a fresh directory, [audits reachable axioms](proofs/RustAudit.lean)
and replays every local module. The first build can fetch upstream Lean
dependencies. `--replay-imports` additionally replays all imports from an
empty kernel environment. Pass `--work-dir /absolute/new/path` to keep
that project, its `lean.path`, audit log and `extraction.json`. The JSON
records the profile, effective release configuration and SHA-256 digests
of the local inputs and generated model. Its digest excludes temporary
paths and timestamps. A successful extraction alone does not establish
that the Lean replay passed.

For a shorter extraction check, run `./extract.sh --check`. To exercise
the checks against changed flags, dependencies, tool revisions and stale
Lean output, run `python3 -B test_extraction.py`. Both commands use the
installed tools. If a local Cargo configuration changes the effective
target or arithmetic settings, the check reports the discrepancy.

For Lean replay alone on another host, run `./check.sh --model-only`.
This mode checks the frozen model and its proofs on the local Lean
platform. It skips extraction and native tests and produces no Rust
evidence. The standalone Rust crate can also be built with ordinary Cargo
on other targets. Neither operation establishes correspondence for a new
target.

For development, use `./extract.sh --write` after editing the Rust library.
Review the generated diff and run `leap build --offline Pilot` inside
`proofs` once dependencies are populated. Finish each cycle with the
official check above.

For a quick example, the existing full fixture consumes 135,168 bytes.
Each extra pair of input paths produces another output line.

```sh
target/release/examples/roster \
  ../../verification/fixtures/flat-1024.public \
  ../../verification/fixtures/flat-1024.proof
```
