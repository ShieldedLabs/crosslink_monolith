# BLINCS-128 certificate verification

The current target is [one full parent over exactly two flat v5 proofs](recursion/full/README.md). A recipient checks the parent against the two ordered public statements and the expected configuration. The relay supplies each explicit roster as private input to that computation. The recipient needs no child proof, roster, hint or raw signature. Repetition never adds stake to a different vote.

The [v5 correspondence map](compact/v5/FULL.md) links the independent verifier, extracted Rust controllers and two-child relation. The [circuit review queue](recursion/full/REVIEW.md) separates checked models from remaining implementation and security obligations. REC-01 through REC-14 record agreement on requirements. The two-child scope supersedes the earlier two-to-eight-child goal. General fan-in and deeper trees are deferred. Technical declaration review and the seven [Metal questions](metal/README.md#audit-queue) remain open.

The [v3 proof map](recursion/README.md) and [earlier review](recursion/REVIEW.md) cover a partial WHIR merge with public reductions. The flat results below keep their original scope.

## Flat certificate verification

**M3 protocol review · Flat proofs only · Recursion excluded**

The [eight M2 decisions](profiles/SUITES.md) and [nine M3 requirements](protocol/REVIEW.md) are agreed. The [proposed compact protocol](protocol/README.md) awaits adoption. Revised SEC-02 requires aggregate unforgeability, including through relays. Extraction is optional. The earlier [M3-08 study](protocol/issued-only/README.md) models `issuedOnly` as one possible proof route. Only an exact statement and proof from an independently established prior honest issuance under the same system and configuration qualify. The verifier always runs. [Try different histories](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules/M3-08) or [inspect the revised Lean statements](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#issued/M3-08). The [generation study](protocol/feasibility/README.md) leaves the 17-bit search obligation open. All 58 M2 human audits remain pending.

The [dependency graph](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules) separates protocol review order from [dependencies in Lean](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules/lean). [Rebuild the current browser](dashboard/BROWSER.md) from the checked M2 release. The [original brief](REVIEW.md), [comparison with earlier Lean goals](CROSSWALK.md), [engine guide](ENGINE.md), [application specification](manual/chapters.md), [review questions](register/packets.toml) and [signed examples](../formal/FlatExistence.lean) describe the underlying evidence.

The [review browser](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/) and [technical manual](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/manual/) use one register. [Replay results](RESULTS.md) identify the checked revisions and release digest. [Register generation](register/README.md) explains the fingerprints, deployment checks and human review process.

## What the code establishes

| Scope | Statement to inspect | Evidence and limits |
| --- | --- | --- |
| Public input | [FlatSpec.Statement](../formal/FlatStatement.lean) and [FlatSpec.decode_admission](../formal/RosterEncoding.lean) | Canonical fixed-width fields, exactly one interpretation of roster rows and an explicit boundary after the hint slots. |
| Roster admission | [Admission.agree](Admission.lean), [Admission.typed](Admission.lean) | An independent [Lean implementation](../formal/RosterReference.lean) and [Rust pilot](rust/src/lib.rs) extracted with Charon and Aeneas each implement the [same predicate](../formal/RosterSpec.lean). They agree on rejection and positive offsets for arbitrary representable inputs. |
| Returned regions | [Admission.admit_agrees](Admission.lean), [Admission.admit_typed](Admission.lean) | Rust separates the remaining proof first. Lean takes the roster first. They return the same roster, hints and remaining bytes. Both readers reject precisely when no admissible prefix exists. |
| Same members in two files | [RosterComparison.fixed_iff](../formal/FlatRosterComparison.lean), [Admission.compare_rosters](Admission.lean) | Compare literal keys and stakes from the proof prefix with a valid disclosed batch under the caller’s requirements. The extracted component only supplies the prefix and remaining regions. |
| Which masks can pass | [MaskExample.possible_iff](../formal/FlatMasks.lean) | Every nonempty, in-range bitmap on an eligible vote has some honest weighted example when the test roster and root may vary. The caller fixes a real roster root independently. |
| Public screening | [Caller.read_iff](../formal/FlatPublic.lean), [Caller.bitmap_iff](../formal/FlatPublic.lean) | Check precommit fields, size, nonempty bitmap and caller pins without consulting a roster or proof. The proposed contract rejects empty selections unconditionally. [Strict quorum](../formal/FlatStatement.lean) implies every valid witness survives this requirement. |
| Raw vote | [FlatSpec.ValidFatPointer](../formal/FlatApplication.lean), [FlatSpec.checkWitness_iff](../formal/FlatWitness.lean) | Validating a disclosed witness checks the vote, all selected signatures, distinct keys, strict stake quorum and the reconstructed ordered commitment. The [exact file decision](../formal/DisclosedVote.lean) covers both Lean byte arrays. Rust bincode and file I/O have test coverage only. |
| BLINCS-128 | [SignatureSpec](../formal/SignatureSpec.lean) and [SignatureCorrectness](../formal/SignatureCorrectness.lean) | The modeled signer with a generated key verifies on any 32-byte application message. No unforgeability, entropy or side-channel claim follows. |
| WOTS-MT counts | [WotsPlacement](../formal/WotsPlacement.lean), [WotsAgreement](../formal/WotsAgreement.lean) | The verifier’s remaining steps are the unique sequence satisfying the four position equations. The sequence determines the 16-byte input node. |
| Bounded BLAKE3 | [Blake3Chunk](../formal/Blake3Chunk.lean), [Blake3Agreement](../formal/Blake3Agreement.lean), [Blake3Application](../formal/Blake3Application.lean) | The prelude-only calculation agrees with the modeled gates and byte functions for the required calls. Each application use satisfies the length and counter checks. Human review must compare the definition with the standard. |
| BLAKE3 rows | [HashTranscript.Plan.checks_iff](../formal/HashTranscript.lean), [SignatureTrace.checks_iff](../formal/SignatureTrace.lean), [FlatTrace.unique_iff](../formal/FlatTrace.lean) | With a fixed witness and direct non-hash operations, accepting every disclosed compression row is equivalent to validity. Exactly one row sequence works for a valid witness. |
| Ordered commitment and overlap | [RosterCommitment](../formal/RosterCommitment.lean), [SignedQuorum](../formal/SignedQuorum.lean) | Equal roots identify the same roster given equal lengths and finite hash separation. Two strict quorums on that roster share more than a third of the stake. |
| Authorisation | [FlatAuthority](../formal/FlatAuthority.lean), [FlatEndorsement](../formal/FlatEndorsement.lean), [FlatBitmap](../formal/FlatBitmap.lean), [FlatLog](../formal/FlatLog.lean), [FlatMessages](../formal/FlatMessages.lean) | Conditional composition for a completed signing history, a submitted bitmap and an optional model where signing continues. Signature provenance, log fidelity, roster binding, extraction and distribution loss need separate evidence. |
| What the caller can infer | [Current authorisation](protocol/issued-only/FlatIssuedAuthority.lean) and [comparison](protocol/issued-only/FlatIssuedTransfer.lean) | Under that optional strategy, new submissions require extraction. Exact prior copies need separate bounds on roster and signing failures at issuance. A two-vote comparison additionally needs a common roster and a cap covering compromise across both observations. |
| Transfer between experiments | [Current transfer](protocol/issued-only/FlatIssuedTransfer.lean#L24-L70) | A simulation must preserve the origin of any exemption. The actual experiment, resource bounds and simulation remain to be supplied. |
| Compact certificate | [Current protocol goals](protocol/issued-only/FlatIssuedGoals.lean), [both machines](protocol/issued-only/FlatIssuedExecution.lean), [original M2 questions](register/README.md) | The proposed v4 candidate, full independent Lean verifier, production Rust correspondence, perfect completeness and security in each model still need qualification. |

The [dependency check](dashboard/separation.py) distinguishes the algorithms from their correctness proofs. The Lean roster reader uses only its module and Lean's prelude. The Rust model uses only its generated module, the prelude and Aeneas. The proofs share the roster specification. The two BLAKE3 calculations share no local definitions. The gate theorem uses both the original wire result and the new compressor agreement theorem. The raw application checker intentionally uses the specification's signature and hash definitions.

The [pinned baseline](baseline.toml) preserves the source, measurement profile, proof fixture and the declaration digest of all 39 original Lean modules. Development of the custom prover and its formal specification continues on `zkpsigs`. The [signature suite checks](profiles/SUITES.md#checks) run on that branch.

The [M3-08 study of uncredited copies](protocol/issued-only/README.md#copies-of-unknown-origin) proves a conditional result. If the same program can receive each input without a credited history within budget, and the full joint output distribution is unchanged for every extractor, the overall guarantee is equivalent to strict extraction. The [Lean statement](protocol/issued-only/FlatIssuedInbox.lean#L21-L48) does not establish these assumptions for production.

The [M7 Metal plan](METAL.md) tracks nine Apple GPU kernels. The [first pilot](metal/README.md) proves that a model of one BLAKE3 dispatch and a numeric projection of its Rust caller agree with the keyed hash reference under explicit conditions. The complete GPU path and fallback remain open. [Seven review groups](metal/README.md#audit-queue) keep these assumptions separate from the original verifier audits.

The published M2 evidence pins an earlier leanVM patch stack. The newer Metal integration on `zkpsigs` changes that stack, so the historical replay rejects the development checkout. To reproduce M2, run the instructions below in a separate clean worktree at the [release commit](https://github.com/ShieldedLabs/crosslink_monolith/tree/c3c4fbdbac238bd60250e15542541b31ed23af4a/pq-fat-pointer/verification). From the repository root, run

```bash
git worktree add --detach ../crosslink-m2 c3c4fbdbac238bd60250e15542541b31ed23af4a
cd ../crosslink-m2/pq-fat-pointer
```

## Reproduce the published release in one command

Use the release commit containing the [record](RESULTS.md) and complete the x86-64 Linux prerequisites below, including `./engine/setup.sh` and `./rust/extract.sh --install` in their indicated directories. From `pq-fat-pointer/verification` in a trusted checkout, run the following.

```bash
run=$(mktemp -d)
python3 -B -m dashboard.reproduce "$run/full"
```

By default the command takes all expected digests from the release record in this checkout. If you also have a separately trusted SHA-256 digest of `checksums.txt`, append `--expect "$digest"` after setting `digest` to its 64 lowercase hexadecimal digits. A mismatch stops the run before it builds anything.

The [reproduction tool](dashboard/reproduce.py) generates both full signed fixtures, rebuilds the local Lean libraries, replays all proofs with stock Lean, regenerates the Rust model and runs the agreement tests. It checks the published register and asks Lean for every named declaration and its transitive axioms. It also builds the manual, worksheets and dashboard from that replay and checks every generated file. It neither reads the public website nor writes to it.

Look for `matched.json` in the new directory after success. It identifies the source, review material and file digests. The directory also contains `replay/` with the original logs and inventory, `declarations.txt` with Lean’s answers and `verification/` with the regenerated static files. A failed run leaves the partial evidence in place. Use a different empty destination for the next attempt. The Git history, dependencies, platform and external review process still require independent trust.

To browse only the regenerated review files locally, serve that directory on loopback and open `http://127.0.0.1:8765/` in Firefox or Chromium. The link back to the benchmark page works on the published site.

```bash
python3 -m http.server 8765 --bind 127.0.0.1 --directory "$run/full/verification"
```

To see when a Lean edit requires a new human review, [compare a proof-only change and a change to the quorum rule](register/README.md#check-a-change-to-the-quorum-rule). The optional command works on temporary copies after a full replay.

## Reproduce the combined check

Use x86-64 Linux. The original comparison environment used Rust 1.99.1, Lean 4.35.0 and Python 3.11 or later. Follow the [Rust prerequisites](rust/README.md#reproduce-on-x86-64-linux) for the portable extraction. The installer uses a separate pinned compiler and prebuilt translators. The release check inspects the selected target, compiler configuration, locked Lean dependencies, exact leanVM patch stack and generated Rust model. Use a trusted checkout and trusted dependency sources.

Start in `pq-fat-pointer` on the verification branch. Use a checkout with the pinned Git history. For a sparse checkout include `pq-fat-pointer`. The [Rust reference manifest](../blincs/reference/Cargo.toml) compiles [the shared source file](../blincs/reference/src/lib.rs) directly. The frozen baseline pins the SHA-256 digest of the same bytes at their historical path. The first run downloads dependencies and needs substantial build space. Lean tooling is unnecessary for a validator running the production verifier.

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
leap build --offline FlatTrace RosterEncoding PilotBridge
leap build --offline FlatAccountability FlatComparison FlatSimulation FlatRosterComparison
leap build --offline FlatEndorsement FlatMasks FlatCoverage FlatLog FlatMessages FlatPublic FlatCopies
leap --offline exe checkSignatureVectors ../blincs/tests/vote.sig
```

Finish each cycle with the combined official check above. It removes inherited Lean and Leap search paths, builds all local libraries in new directories with the official compiler and Lake cache disabled, checks that every proof module is registered and restricts transitive axiom dependencies to `propext`, `Classical.choice` and `Quot.sound`. The two projects import the same pinned upstream libraries where their closures overlap. `leanchecker --fresh` rechecks the joint import closure in a new kernel environment. The inventory reads those same checked artifacts. Test adapters, metadata exporters and pretty printers are outside the trusted proof terms.

Leap and stock Lean differed on reducing literal UTF-8 domain strings and the simplification cost of a signature-layer proof. The source now makes those reductions explicit. During the BLAKE3 work, the stock elaborator timed out on a rewrite that passed with Leap. A separate `Blake3Agreement.packed` lemma handles the four control words at the default limit on both tools. The Leap executable targets work for fixture iteration where direct `--run` could not resolve imports. The official scripts always execute the adapters with the pinned official Lean. In the combined exporter the Aeneas custom `do` printer is disabled to handle partially applied generated recursors. Only display text is affected.

## Reading the test evidence

[Compare two results on the same statement](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#compare/full) or [check the strict stake threshold](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#compare/quorum). The paired examples use the recorded outputs and link each case to its source, measurements and review questions.

[Browse the cases](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#examples) or open [the checked TSV](register/examples.tsv). It contains each input’s SHA-256 and length, expected answer, public screen, Lean and native Rust results, any direct Aeneas execution and whether the disclosed plan was also run. No private keys or signature bytes are exported in that file.

* The [public screening adapter](../formal/PublicCli.lean) handles every statement without reading either proof or witness bytes. It checks the header against a separate Python implementation, exercises both bitmap policies and varies the vote, count and commitment pins.
* [Direct model runs](RunAdmission.lean) invoke the extracted Rust functions on 312 admission cases. The generated code is unchanged. `RustPilot.packed_eq` certifies an equivalent, faster conversion to the Aeneas length-indexed slice representation. The 1 MiB fixtures require a larger stack for the interpreter’s list conversion. The direct test uses `lean -s 1048576` on these local fixtures. The other 16 cases require long row scans in a list-based model and are explicitly marked `skipped`. The proofs [Admission.execute_agrees](Admission.lean) and [Admission.executeParts_agrees](Admission.lean) cover all representable slice lengths. The interpreter rebuilds large lists for the translated slice operations. Allow several minutes for the 1 MiB test even in a short run. This cost belongs to the model test.
* [Admission cases](check_admission.py) compare the offset, all three returned regions and rejection for 328 cases. On every success each reader checks that the three regions reproduce the input byte for byte. They include the actual 1,024-member statement and proof prefix, partial buffers, maximum stakes, duplicate keys, unused bits and quorum boundaries.
* [Combined roster cases](../formal/FlatRosterComparison.lean) use the caller’s expected statement, a signed batch and a proof buffer. The [driver](../formal/RosterComparisonCli.lean) reads these local test inputs into memory before invoking the size-checked Lean function. Native Rust checks the proof prefix separately. The [13 recorded trials](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#compare/full) include a comparison of all 53,248 membership bytes between the height-10 vote and the archived proof. Only this trial uses a complete production proof. See `checked.rosters` in the [register](register/register.json) or download `rosters.tsv` on the comparison page.
* [Application cases](check_application.py) exercise all eight subsets of a three-member roster and vary the vote, commitment, order, signer presence, public keys and signature fields. Twelve of these cases check field widths, row counts, truncation and option tags. In full runs [14 sparse cases](../statement/examples/mask_fixture.rs) derived from the public height-10 fixture exercise the exact threshold and the next weight, including the last bit of a 1,024-member roster. The ordered commitment is recomputed for each stake assignment. The independent [Lean decoder](../formal/WitnessEncoding.lean) has exact prefix and suffix laws. Decoded small cases also compare the direct checker with the ordered reference expansion.
* [WOTS-MT placements](../formal/WotsPlacement.lean) use sorted positions and binomial sums to check the chain counts without invoking the decoder. The [runner](../formal/UnrankVectors.lean) accepts 43 comparison rows and rejects seven variants per row, including an order change that preserves counts and total work. It emits the same TSV with no arguments.
* [BLAKE3 vectors](../formal/ApplicationHashVectors.lean) compare both calculations with all 17 published keyed and derivation examples through 1,024 bytes and 11 keyed output windows at offset 64. Additional checks cover short and long keys, overlong inputs and boundary offsets. See [the standard](https://github.com/BLAKE3-team/BLAKE3-specs/blob/ac784c9f22a48327782f042ec2f4d8126b3b1744/blake3.tex#L200-L468) for the bounded operations.
* [Compression checks](../formal/CheckCompression.lean) independently reconstruct both signed message plans from the public fixture. They compare every request and answer against the Rust engine and check wires and carry words. The [Rust agreement script](../formal/check-agreement.sh) additionally checks the full wire matrix and requires named tests to actually run. Its historical regression tests confer no recursive coverage.
* [Signature vectors](../formal/SignatureVectors.lean) exercise the pinned signature profile. Routine [signing vectors](../formal/SigningVectors.lean) check domains, leaves and sampled paths. Both full modes additionally compile the official Lean signer in a separate directory, reconstruct the entire public signature and verify all 6,656 bytes. Run `lake exe checkSigningVectors --full ../blincs/tests/vote.sig` in `formal` for this one test. The complete test is substantially slower than sampled paths.
* [Baseline checks](register/performance.py) recompute the Intel results from 24 measured flat runs, following the measured executable’s digest when labels switch. They compare the original log files to the pinned Git revision. This check uses historical records. It never runs the prover.

No successful test grants a human approval. Each independent reviewer should compare the intended property with the statement and its dependencies, including any external assumptions.
