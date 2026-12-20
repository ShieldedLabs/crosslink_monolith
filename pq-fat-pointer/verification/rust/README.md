# Verified roster prefix for one flat vote

**Flat only. Recursion is excluded.** This pilot checks roster admission
and returns the offset of the remaining proof. A positive result alone
cannot authorise a vote. The verifier must still bind the roster to the
caller's commitment, check the hints, authenticate the signatures and
verify the remaining certificate.

## What to review

The portable [Rust function](src/lib.rs) takes statement and proof
byte slices. It returns zero on rejection and the exact number of
consumed proof bytes on success. It requires no allocation or external
Rust dependencies. The [test driver](examples/roster.rs) handles file I/O
separately.

| Input | Checked here |
| --- | --- |
| Statement | Exactly 238 bytes. Nonzero little-endian height at offset 64. Top bit of byte 75 set for precommit. Little-endian roster length at 76 in the range 1–1,024. |
| Bitmap | 1,024 bits from byte 78, least significant bit first in each byte. All positions outside the roster are clear. |
| Roster | Each 52-byte row has a 48-byte key and positive little-endian 32-bit stake. Every pair of keys is distinct, including keys of non-signers. |
| Quorum | Three times selected stake strictly exceeds twice total stake. Both totals and products fit in 64 bits. |
| Envelope | At most 1 MiB. The roster and 80 bytes per selected signer must fit. The caller receives the exact offset after the last hint slot. Extra bytes belong to the rest of the proof. |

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

The result uses Aeneas's total `WP.spec`. Its [semantics](https://github.com/AeneasVerif/aeneas/blob/5a392f4b80a4d0d05abc240eb2a7fa70622a9a35/backends/lean/Aeneas/Std/WP.lean)
exclude both failure and divergence. Each loop proof decreases a natural
remaining length. Only the list interface requires explicit premises
that both lengths fit in `usize`. Slices already carry this bound.

### Scope and trust assumptions

The Lean theorem covers `RustRoster.prefix_len` and every helper reached
from it in [the generated model](proofs/RustRoster.lean). The source claim
concerns `rust_roster::prefix_len` in [src/lib.rs](src/lib.rs). The CLI,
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
  conversion and its models of indexing, lengths, casts, shifts, checked
  arithmetic and control flow. The [extraction recipe](extract.sh) uses
  Rust 2024, overflow checks, the default sysroot and no optional features.
  Regeneration checks source/model synchronisation. It cannot establish
  the correctness of those translators or of native code generation.
* The official Lean kernel checks the proofs. The local declaration
  audit allows only `propext`, `Classical.choice` and `Quot.sound` in
  their transitive axiom dependencies. Reviewers must still check the
  meaning of the definitions and assumptions.

## Reproduce on x86-64 Linux

Use Bash, curl, GNU coreutils, Git, Python 3.11+, a C linker, rustup and
Elan. Run from this directory.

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
that project, its `lean.path` and the audit log for downstream proofs.

For development, use `./extract.sh --write` after editing the Rust library.
Review the generated diff and run `leap build --offline Pilot` inside
`proofs` once dependencies are populated. Finish each cycle with the
official check above.

For a quick example, the existing full fixture consumes 135,168 bytes.
Each extra pair of input paths produces another output line.

```sh
target/release/examples/roster \
  ../../lean/tests/vectors/packed-1024.public \
  ../../engine/tests/vectors/flat-1024.proof
```
