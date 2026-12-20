# BLINCS-128 flat certificate verification

**Design checkpoint M2 · Flat proofs only · Recursion excluded**

This checkpoint proposes what a verified vote establishes. Approval comes before selecting a compact proof protocol. Start with the [review brief](REVIEW.md), [comparison with earlier Lean goals](CROSSWALK.md), [engine guide](ENGINE.md), [application and security specification](manual/chapters.md), [review questions](register/packets.toml) and [signed examples](../formal/FlatExistence.lean).

The [review browser](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/) and [technical manual](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/manual/) use one register. [Replay results](RESULTS.md) identify the checked revisions and release digest. [Register generation](register/README.md) explains the fingerprints, deployment checks and human review process.

## What the code establishes

| Scope | Statement to inspect | Evidence and limits |
| --- | --- | --- |
| Public input | [FlatSpec.Statement](../formal/FlatStatement.lean) and [FlatSpec.decode_admission](../formal/RosterEncoding.lean) | Canonical fixed-width fields, exactly one interpretation of roster rows and an explicit boundary after the hint slots. |
| Roster admission | [Admission.agree](Admission.lean), [Admission.typed](Admission.lean) | An independent [Lean implementation](../formal/RosterReference.lean) and [Rust pilot](rust/src/lib.rs) extracted with Charon and Aeneas each implement the [same predicate](../formal/RosterSpec.lean). They agree on rejection and positive offsets for arbitrary representable inputs. |
| Which masks can pass | [MaskExample.possible_iff](../formal/FlatMasks.lean) | Every nonempty, in-range bitmap on an eligible vote has some honest weighted example when the test roster and root may vary. The caller fixes a real roster root independently. |
| Public screening | [Caller.read_iff](../formal/FlatPublic.lean), [Caller.bitmap_iff](../formal/FlatPublic.lean) | Check precommit fields, size, nonempty bitmap and caller pins without consulting a roster or proof. The proposed contract rejects empty selections unconditionally. [Strict quorum](../formal/FlatStatement.lean) implies every valid witness survives this requirement. |
| Raw vote | [FlatSpec.ValidFatPointer](../formal/FlatApplication.lean), [FlatSpec.checkWitness_iff](../formal/FlatWitness.lean) | Validating a disclosed witness checks the vote, all selected signatures, distinct keys, strict stake quorum and the reconstructed ordered commitment. The [exact file decision](../formal/DisclosedVote.lean) covers both Lean byte arrays. Rust bincode and file I/O have test coverage only. |
| BLINCS-128 | [SignatureSpec](../formal/SignatureSpec.lean) and [SignatureCorrectness](../formal/SignatureCorrectness.lean) | The modeled signer with a generated key verifies on any 32-byte application message. No unforgeability, entropy or side-channel claim follows. |
| WOTS-MT counts | [WotsPlacement](../formal/WotsPlacement.lean), [WotsAgreement](../formal/WotsAgreement.lean) | The verifier’s remaining steps are the unique sequence satisfying the four position equations. The sequence determines the 16-byte input node. |
| Bounded BLAKE3 | [Blake3Chunk](../formal/Blake3Chunk.lean), [Blake3Agreement](../formal/Blake3Agreement.lean), [Blake3Application](../formal/Blake3Application.lean) | The prelude-only calculation agrees with the modeled gates and byte functions for the required calls. Each application use satisfies the length and counter checks. Human review must compare the definition with the standard. |
| BLAKE3 rows | [HashTranscript.Plan.checks_iff](../formal/HashTranscript.lean), [SignatureTrace.checks_iff](../formal/SignatureTrace.lean), [FlatTrace.unique_iff](../formal/FlatTrace.lean) | With a fixed witness and direct non-hash operations, accepting every disclosed compression row is equivalent to validity. Exactly one row sequence works for a valid witness. |
| Ordered commitment and overlap | [RosterCommitment](../formal/RosterCommitment.lean), [SignedQuorum](../formal/SignedQuorum.lean) | Equal roots identify the same roster given equal lengths and finite hash separation. Two strict quorums on that roster share more than a third of the stake. |
| Authorisation | [FlatAuthority](../formal/FlatAuthority.lean), [FlatEndorsement](../formal/FlatEndorsement.lean), [FlatBitmap](../formal/FlatBitmap.lean), [FlatLog](../formal/FlatLog.lean), [FlatMessages](../formal/FlatMessages.lean) | Conditional composition for a completed signing history, a submitted bitmap and an optional model where signing continues. Signature provenance, log fidelity, roster binding, extraction and distribution loss need separate evidence. |
| Compact certificate | [FlatContract](../formal/FlatContract.lean), [FlatRefinement](../formal/FlatRefinement.lean), [FlatGames](../formal/FlatGames.lean), [FlatGoals](../formal/FlatGoals.lean), [FlatCopies](../formal/FlatCopies.lean), [FlatExecution](../formal/FlatExecution.lean), [FlatCoverage](../formal/FlatCoverage.lean) | Proposed interfaces, experiments and implication theorems. The proof protocol, full independent Lean verifier, production Rust correspondence, completeness and classical and quantum security remain open. |

The [dependency check](dashboard/separation.py) distinguishes the algorithms from their correctness proofs. The Lean roster reader uses only its module and Lean's prelude. The Rust model uses only its generated module, the prelude and Aeneas. The proofs share the roster specification. The two BLAKE3 calculations share no local definitions. The gate theorem uses both the original wire result and the new compressor agreement theorem. The raw application checker intentionally uses the specification's signature and hash definitions.

The [pinned baseline](baseline.toml) preserves the source, measurement profile, proof fixture and the declaration digest of all 39 original Lean modules. This work adds new claims on the separate `formal/blincs-flat` branch. The old benchmarks concern the existing production engine. The pilot does not change that engine or extend its security claims.

## Reproduce the combined check

Use x86-64 Linux. The original comparison environment used Rust 1.99.1, Lean 4.35.0 and Python 3.11 or later. Follow the [Rust prerequisites](rust/README.md#reproduce-on-x86-64-linux) for the portable extraction. The installer uses a separate pinned compiler and prebuilt translators. The release check inspects the selected target, compiler configuration, locked Lean dependencies, exact leanVM patch stack and generated Rust model. Use a trusted checkout and trusted dependency sources.

Start in `pq-fat-pointer` on the verification branch. Use a checkout with the pinned Git history. For a sparse checkout include `pq-fat-pointer` and `crosslink_zkp_epoch/src`. The [Rust reference manifest](../blincs/reference/Cargo.toml) compiles [a single shared source file](../../crosslink_zkp_epoch/src/blincs.rs) directly. The baseline also pins its SHA-256 digest. The first run downloads dependencies and needs substantial build space. Lean tooling is unnecessary for a validator running the production verifier.

```bash
set -euo pipefail
./engine/setup.sh
cd verification
./rust/extract.sh --install
run=$(mktemp -d)
./check.sh --full --work-dir "$run/replay"
python3 -B -m register "$run/replay"
python3 -B -m dashboard.inspect_lean "$run/replay" APP-04 IMP-01
python3 -B -m dashboard "$run/replay" --out "$run/verification"
```

Use `--work-dir` with an absolute directory that does not exist yet. The script keeps the run there, including separate fresh workspaces, extraction evidence, exact input lists, kernel and test logs, and the complete declaration inventory. Without this option it uses a temporary directory that is removed on exit. Only a full run can refresh the published register. The dashboard command verifies the checked-in lock again and builds the [Verso](https://github.com/leanprover/verso) manual on the same Lean toolchain.

A short run omits the two large signed votes. It still replays the kernel, regenerates Rust and runs the small cases. It can only produce a local preview of the register.

```bash
./check.sh --work-dir "$run/small"
python3 -B -m register "$run/small" --preview
```

To reuse existing full fixtures, replace `--full` with `--full-fixtures /absolute/path`. The path must contain `h10.public`, `h10.batch`, `h11.public` and `h11.batch` from the public test fixture generator. Both paths check the [pinned SHA-256 digests](../engine/measurements/blake3/full.sha256) and actually verify all signatures in both votes.

## Development loop and final kernel

Use [Leap](https://github.com/zksecurity/leap) for short iterations. The tested development build is `4.35-0.10`. From `pq-fat-pointer/formal` after the pinned packages and development cache are available, run the following.

```bash
leap build --offline FlatTrace
leap build --offline FlatEndorsement FlatMasks FlatCoverage FlatLog FlatMessages FlatPublic FlatCopies
leap --offline exe checkSignatureVectors ../blincs/tests/vote.sig
```

Finish each cycle with the combined official check above. It removes inherited Lean and Leap search paths, builds all local libraries in new directories with the official compiler and Lake cache disabled, checks that every proof module is registered and restricts transitive axiom dependencies to `propext`, `Classical.choice` and `Quot.sound`. The two projects import the same pinned upstream libraries where their closures overlap. `leanchecker --fresh` rechecks the joint import closure in a new kernel environment. The inventory reads those same checked artifacts. Test adapters, metadata exporters and pretty printers are outside the trusted proof terms.

Leap and stock Lean differed on reducing literal UTF-8 domain strings and the simplification cost of a signature-layer proof. The source now makes those reductions explicit. During the BLAKE3 work, the stock elaborator timed out on a rewrite that passed with Leap. A separate `Blake3Agreement.packed` lemma handles the four control words at the default limit on both tools. The Leap executable targets work for fixture iteration where direct `--run` could not resolve imports. The official scripts always execute the adapters with the pinned official Lean. In the combined exporter the Aeneas custom `do` printer is disabled to handle partially applied generated recursors. Only display text is affected.

## Reading the test evidence

[Browse the cases](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#examples) or open [the checked TSV](register/examples.tsv). It contains each input’s SHA-256 and length, expected answer, public screen, Lean and native Rust results, any direct Aeneas execution and whether the disclosed plan was also run. No private keys or signature bytes are exported in that file.

* The [public screening adapter](../formal/PublicCli.lean) handles every statement without reading either proof or witness bytes. It checks the header against a separate Python implementation, exercises both bitmap policies and varies the vote, count and commitment pins.
* [Direct model runs](RunAdmission.lean) invoke the extracted Rust function on 312 admission cases. The generated code is unchanged. `RustPilot.packed_eq` certifies an equivalent, faster conversion to the Aeneas length-indexed slice representation. The 1 MiB fixtures require a larger stack for the interpreter’s list conversion. The direct test uses `lean -s 1048576` on these local fixtures. The other 16 cases require long row scans in a list-based model and are explicitly marked `skipped`. The proof [Admission.execute_agrees](Admission.lean) covers all representable slice lengths.
* [Admission cases](check_admission.py) compare accepted offsets and rejection for 328 cases. They include the actual 1,024-member statement and proof prefix, partial buffers, maximum stakes, duplicate keys, unused bits and quorum boundaries.
* [Application cases](check_application.py) exercise all eight subsets of a three-member roster and vary the vote, commitment, order, signer presence, public keys and signature fields. Twelve of these cases check field widths, row counts, truncation and option tags. In full runs [14 sparse cases](../statement/examples/mask_fixture.rs) derived from the public height-10 fixture exercise the exact threshold and the next weight, including the last bit of a 1,024-member roster. The ordered commitment is recomputed for each stake assignment. The independent [Lean decoder](../formal/WitnessEncoding.lean) has exact prefix and suffix laws. Decoded small cases also compare the direct checker with the ordered reference expansion.
* [WOTS-MT placements](../formal/WotsPlacement.lean) use sorted positions and binomial sums to check the chain counts without invoking the decoder. The [runner](../formal/UnrankVectors.lean) accepts 43 comparison rows and rejects seven variants per row, including an order change that preserves counts and total work. It emits the same TSV with no arguments.
* [BLAKE3 vectors](../formal/ApplicationHashVectors.lean) compare both calculations with all 17 published keyed and derivation examples through 1,024 bytes and 11 keyed output windows at offset 64. Additional checks cover short and long keys, overlong inputs and boundary offsets. See [the standard](https://github.com/BLAKE3-team/BLAKE3-specs/blob/ac784c9f22a48327782f042ec2f4d8126b3b1744/blake3.tex#L200-L468) for the bounded operations.
* [Compression checks](../formal/CheckCompression.lean) independently reconstruct both signed message plans from the public fixture. They compare every request and answer against the Rust engine and check wires and carry words. The [Rust agreement script](../formal/check-agreement.sh) additionally checks the full wire matrix and requires named tests to actually run. Its historical regression tests confer no recursive coverage.
* [Signature vectors](../formal/SignatureVectors.lean) exercise the pinned signature profile. Routine [signing vectors](../formal/SigningVectors.lean) check domains, leaves and sampled paths. Both full modes additionally compile the official Lean signer in a separate directory, reconstruct the entire public signature and verify all 6,656 bytes. Run `lake exe checkSigningVectors --full ../blincs/tests/vote.sig` in `formal` for this one test. The complete test is substantially slower than sampled paths.
* [Baseline checks](register/performance.py) recompute the Intel results from 24 measured flat runs, following the measured executable’s digest when labels switch. They compare the original log files to the pinned Git revision. This check uses historical records. It never runs the prover.

No successful test grants a human approval. Each independent reviewer should compare the intended property with the statement and its dependencies, including any external assumptions.
