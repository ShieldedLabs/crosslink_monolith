# Human review of the BLINCS flat certificate

**M2 audit register · Flat only · Recursion excluded.** The [accepted design](../profiles/SUITES.md) and [M3 record](../protocol/REVIEW.md) are separate from approval of a human audit. [Explore the dependencies](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules/lean). The [public browser](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/) and [Verso manual](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/manual/) are two views of the same record. The original release starts with every human decision pending.

## How to read a question

1. Read the ordinary-language question in [packets.toml](packets.toml). Check the claim against the intended Crosslink behaviour. Record any assumption that is missing, even if all current tests pass.
2. Follow the first declaration to its pinned Lean source and inspect its elaborated statement. Check the quantifiers and the order of the arguments. For definitions and data types inspect the defining equations, fields and constructors. Follow the other named declarations and transitive dependencies as needed. The displayed Lean type is a reading aid. The exact kernel expression is available alongside it.
3. Inspect the trust assumptions, external library imports and open obligations. Look separately at the formal result, implementation coverage, human judgment of the statement and evidence for the current build.
4. Match the reviewed source revision and both fingerprints against the [lock](register.json). Reproduce the official build for that source. Record human feedback outside the generated files, then append the decision as described below.

An **open** packet identifies a goal without claiming a construction. A **definition** describes a mathematical object. A **conditional** packet proves an implication with important remaining premises. A **proved** packet means that the specified theorem was checked with its stated hypotheses. These labels classify the primary declaration. They do not assert that all the goals mentioned in a packet have been discharged. A pilot theorem applies to the extracted roster function for its specified inputs. The remaining production code is outside that theorem.

### Read the declarations with stock Lean

Use `python3 -B -m dashboard.inspect_lean "$replay" APP-04 IMP-01` from `pq-fat-pointer/verification`. Pass one or more question IDs, or `--all` to list every named declaration. This [read-only tool](../dashboard/inspect_lean.py) first checks your completed replay against the register. It then imports `Replay` using the pinned official compiler and the recorded build paths. It asks Lean to show declaration types and definitions and to run `#print axioms` separately for every distinct root. It checks those axiom sets against the export.

The command uses the compiled modules from your own trusted replay. It does not execute the worksheet or take Lean code from a website. The kernel replay itself still belongs to `check.sh`.

### Review one decision or the full collection

The [design brief](../REVIEW.md) lists primary questions and a supporting reading order for each decision. The [build](../dashboard/brief.py) requires every open goal to appear among the primary questions and each question to belong to exactly one decision. The decision page links to the individual records. The labels guide reading and never assign a reviewer.

Use **Download all worksheets** on the [decision page](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#decision) to get a ZIP containing the reading order, all worksheets, manual chapters, declaration roles, register and cases. Open `README.md` in the unpacked folder. The internal checksums help detect copying errors. To check provenance, use the static release checksums and a trusted copy of their digest. The collection contains no program to run and cannot submit a decision.

### Take one question offline

Choose **Download review worksheet** on a question, or use its worksheet link in the manual. The text file contains the review prompts, limits, assumptions, statuses, both fingerprints, register digest, source links and the readable expressions of all named declarations. Use the register, the pinned source and the full replay to check the transitive dependencies and proof terms. Worksheet notes are private working material unless you share them. They cannot be submitted as a decision through the website.

The proof input revision and review material revision serve different purposes. The first identifies the sources replayed by Lean and the Rust checks. The second adds the generated register and the presentation used by reviewers. A local render from uncommitted review files identifies itself as a preview instead of linking to an older Git record. A change in the register, even a human decision with unchanged Lean expressions, gives every worksheet a new URL.

### Trace a dependency

Use **Trace dependencies** on a question to see just that question's named declarations, their transitive meanings and the additional proof evidence. The catalogue role on the main index instead reflects all questions together. The [comparison with the baseline](../CROSSWALK.md) explains the original module labels.

Open a declaration and choose a question in **Review dependencies**. The browser shows a shortest path through local Lean names and labels each step by the type, definition or proof term which mentions the next name. Meaning paths use only types and definitions. A proof-only path crosses at least one proof edge. Different paths can lead to the same declaration. The URL remembers the question when you share it. Assumptions, recorded axioms, tool versions and build inputs can also affect a fingerprint. Check these separately.

### Check a change to the quorum rule

After a complete replay, run this optional comparison from `pq-fat-pointer/verification`. The example assumes `$run/full` is the output of [the reproduction command](../README.md#reproduce-the-published-release-in-one-command). If you ran `check.sh` directly, use its work directory.

```bash
python3 -B -m dashboard.review_changes "$run/full/replay"
```

[The comparison](../dashboard/review_changes.py) selects `FlatSpec.Admissible.signers_nonempty` from [APP-03](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/APP-03). Its conclusion says every admissible roster has at least one selected position. The word “admissible” carries the quorum rule through a [structure constructor](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#lean/FlatSpec.Admissible.mk).

The command checks the original release and lists every question whose meaning depends on the admission constructor. Trace any of them in the [declaration browser](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#lean/FlatSpec.Admissible.mk/APP-03). It then makes two temporary copies of `FlatStatement.lean`, compiles both and replays each with the pinned official kernel. It requires an identical immediate theorem type and unchanged axiom set. It then checks how the two transitive fingerprints respond.

| Isolated edit | Meaning | Evidence |
| --- | --- | --- |
| Prove nonempty selection using positivity of total stake | Unchanged | Changed |
| With that same proof script, replace `2T < 3S` with `2T ≤ 3S` | Changed | Changed |

For total stake `T = 6` and selected stake `S = 4`, the proposed rule rejects equality (`12 < 12` is false). Only the second temporary copy uses an inclusive threshold. It would accept equality. The two copies have identical proof scripts and differ by just the comparison operator. The [recorded boundary example](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#compare/quorum) exercises the actual strict rule.

The output digests cover a single named theorem with the surrounding review inputs held constant. The full APP-03 fingerprints include other declarations, wording, assumptions and build information. The experiment does not rebuild downstream consumers against a changed contract. It records no review and changes no project files.

### Check which implementations share code

The [separation check](../dashboard/separation.py) follows names in the local elaborated declarations. The public statement reader can use the byte layout and roster byte helpers. It cannot call a signature verifier or use a witness. The executable test adapter must invoke the translated Rust entry point and its agreement proof must use the certified input conversion. It checks type and definition edges, then the additional proof dependencies. The Lean algorithm can refer to the Lean prelude and its own module. The extracted algorithm can refer to its generated module, Aeneas and the prelude. Neither algorithm may depend on the other algorithm or the common roster predicate. Both correctness theorems must mention the same predicate in their statements, and the joint agreement proof must depend on both correctness results.

For BLAKE3, the direct keyed and derivation roots must use only `Blake3Chunk` and the prelude. Their counterparts may use `ApplicationHash`, `Compression` and the prelude. Agreement statements must mention both computations. The gate proof must also use the original wire theorem and the new compression theorem.

Lean may generate a definition’s equation theorem in more than one module. The [exporter](../../formal/DeclarationExport.lean) checks that the generated type and proof match before keeping a shared name. All origins contribute to module locks. To reconstruct the original baseline, keep the first alphabetically sorted owner among the original modules, even when a new one sorts earlier. A new owner cannot hide an excluded module.

The evidence page lists the 33 local declarations shared by the two proofs in the current release. It also shows the local modules and directly referenced external libraries of the application relation and disclosed witness checker. The latter uses specification definitions. This check uses the compiler export, with the same trust assumptions as the register. It cannot establish independent authorship, check a compiler's native output or inspect paths inside third-party libraries.

For WOTS-MT, the sorted position equations in `WotsPlacement` cannot call the greedy implementation in `Unrank` or vice versa. The agreement statement must refer to both.

### Inspect individual executions

Open [Test cases](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#examples) to filter by outcome, stage, size, label, file digest or disclosed plan comparison. The [TSV](examples.tsv) includes the public screen verdict, expected result, Lean and native Rust answers and the outcome of direct Aeneas execution where applicable. The model column uses `skipped` for long roster scans and `outside` for raw votes. All 328 admission cases fall under the universal agreement theorem. A positive integer is the admission offset. It carries no implication about proof validity. A raw vote decision instead checks the supplied witness against the statement. The file contains only deterministic case labels, sizes, hashes and outcomes.

The replay writes `admission.tsv` and `vote.tsv` in the work directory only after the subprocess outputs have matched their expected results. The register checks the scopes, sizes, offsets, digests, counts, uniqueness of labels within each scope and agreement with both implementations. Its build fingerprint includes the combined file digest. Re-running or changing a test leaves the semantic hash intact unless it also changes meaning or assumptions.

The [combined roster trials](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#compare/full) reuse named vote cases from that TSV. In `checked.rosters`, `pins` identifies the source of the caller’s statement and `vote` identifies the submitted vote. The policy `mode` specifies whether the signer set must also match. `proof` identifies the input buffer by SHA-256. A second digest identifies the member region when admission succeeds. The two results are the native Rust admission and the combined Lean comparison. The download `rosters.tsv` in the offline bundle and on the comparison page combines both outputs with the SHA-256 values for the input files and the admitted roster. Find the caller and vote case names in the `vote` rows of `examples.tsv`. The latter checks actual bytes in the files. Neither result covers proof verification.

## What is locked

| Record | Contents |
| --- | --- |
| [baseline.toml](../baseline.toml) | Original 39 modules, declarations digest, proof and public input digests, upstream patches and recorded performance profile. |
| [examples.tsv](examples.tsv) | Raw bytes are identified by SHA-256. Every recorded row must match a fresh replay. |
| [modules.toml](modules.toml) | Role and scope of each additional proof module. The baseline classifications are inherited separately. Unclassified and duplicate modules fail the build. |
| [packets.toml](packets.toml) | Stable question IDs, named roots, explanations, explicit obligations and trust boundaries. Historical or unadapted dependencies cannot enter a current question. |
| [reviews.toml](reviews.toml) | Owner appointments and chronological human decisions. Only a decision by a designated person can mark a question reviewed. |
| [surface.tsv](surface.tsv) | Named roots and the public source declarations of the new modules, including supporting claims. Inspect additions and removals in the diff. |
| [register.json](register.json) | Reproducible record of inputs, toolchain and test evidence, original inventory, per-module fingerprints, review questions and their history. The source pin identifies the proof inputs. Later commits can add publication material without changing that pin. |

The [Lean exporter](../../formal/DeclarationExport.lean) records fully elaborated declarations, including implicit arguments, universes and instances. The [indexer](../inventory/index.py) resolves the dependency graph and records shared generated names. The full build produces `inventory.json` in the replay directory. The browser publishes the term data in smaller files. Inspect the [canonical encoding](core.py) and [review rules](build.py) when interpreting a fingerprint.

* **Meaning** covers the selected declarations, their transitive types and definition bodies, dependencies of the resulting expressions, axiom sets, relevant assumptions, question text and dependency pins. The Rust pilot also includes its exact source, target, profile and extraction pins. Editing an imported definition can affect many questions. Extra Rust source changes, including comments, conservatively require another review of affected pilot packets.
* **Evidence** additionally covers theorem proof terms and proof dependencies, all measured input files, build and toolchain pins and the replay and test profile. A proof-only edit that leaves the meaning unchanged retains the human decision and flags changed evidence. A change in axioms or assumptions can invalidate the meaning too.
* **Coverage** includes all indexed private, generated and public declarations. The catalogue distinguishes named roots, transitive meaning and proof dependencies, supporting helpers, baseline roles and compiler helpers. Partial compiler helpers are excluded from logical review dependencies. A new public helper requires explicit inspection of the surface diff. Whether a helper should become a named root is a human decision.

These checks assume a trusted checkout, build machine, dependencies and review history. They compare local files with recorded values. They provide no independent authentication of a person's identity, a remote review, a compiler or a running binary. The Git history and the linked external records are essential for independent review.

## Recording a human decision

Only after a real appointment, change the appropriate empty array in [reviews.toml](reviews.toml) into TOML array-of-table entries. Keep empty arrays at the top until they receive their first entry. Never use machine-generated reviewer identities, sample decisions or this design discussion as approval.

* Each `[[reviewers]]` entry requires `id`, `name`, `packets` (an array of question IDs) and `appointment` (an HTTPS link to the owner's designation).
* Each `[[decisions]]` entry requires the question `id`, reviewer `person`, `decision` (`"reviewed"` or `"withdrawn"`), quoted ISO calendar `date`, HTTPS `record` of the review, a nonempty `note` and all five coordinates below. Independently check the external record and the reviewed revision. All of this material becomes public.
* Append to each question in date order. Withdrawals must match the active review's revision and fingerprints. Retain the old entries. The tool checks for removed appointments and history against the existing lock and the committed copy at HEAD before a refresh. Inspect the diff against the previous trusted release as part of code review.

Run this read-only command from `pq-fat-pointer/verification`. Set `revision` to the full Git ID of the material that was examined. Use the release revision shown on the worksheet. The source revision alone may predate the register.

```bash
python3 -B -m register.anchors APP-01 "$revision"
```

The output gives `release` and `source` (40 hexadecimal digits each) and the SHA-256 digests `register`, `meaning` and `evidence` (64 digits each). Match all five to the reviewer’s copy. The register builder reads the committed snapshot with Git replacements disabled, checks both ancestor relationships and checks that the full replay record and per-case digest agree. The command grants no approval. It cannot establish that a reviewer was authorised or that the committed checks ran honestly.

No active decision yields `pending`. A changed meaning yields `stale`. A matching meaning yields `reviewed` with separate current or changed evidence. A withdrawal returns the question to `pending`. Refreshing evidence cannot grant a human decision.

## Reproduce and publish

Run the [combined official check](../README.md#reproduce-the-combined-check) from a clean checkout. From `pq-fat-pointer/verification`, use the resulting absolute replay path in `$replay`. These commands check a published lock without rewriting it.

```bash
python3 -B -m unittest register.test_register dashboard.test_render
python3 -B -m register "$replay"
python3 -B -m dashboard "$replay" --out "$out"
```

The destination `$out` must be new. The build writes `checksums.txt` over all static files except that list itself. Compare its SHA-256 against the independently obtained [release record](../RESULTS.md). To check the listed hashes, detect missing or extra files and verify the digest of the list, use `python3 -B -m dashboard.checksums "$out" --expect "$digest"` with that trusted digest. A checksum served by the same website as its content cannot authenticate the publisher.

Serve the generated site over HTTP on loopback for local testing. With Playwright and Chromium available, run `node dashboard/browser-test.cjs "$out" "$screens"`. For Playwright Firefox run `REVIEW_BROWSER=firefox node dashboard/browser-test.cjs "$out" "$screens"`. The optional `CHROMIUM_BIN` and `FIREFOX_BIN` variables select compatible executables. Deploy the contents at `/verification/` only after checking the register and the static links, reading the diff and checking desktop and mobile behaviour. The renderer validates term hashes, links and the manual before returning successfully.

A short build accepts `python3 -B -m register "$replay" --preview` for local inspection. To produce a new lock, commit the exact proof inputs first. Run a full official replay. Use the full revision of the tested source below, then review the changed questions, public surface and history before committing either generated file.

```bash
python3 -B -m register "$replay" --source "$revision" --write
python3 -B -m register "$replay"
git diff -- register/register.json register/surface.tsv
```

Register generation requires matching input snapshots from before the build and after the export, successful kernel and axiom audits, a matching extraction and Rust agreement records, and both full signed votes for a public release. The dashboard command independently reconstructs and compares the register. The scripts never publish or push on their own.
