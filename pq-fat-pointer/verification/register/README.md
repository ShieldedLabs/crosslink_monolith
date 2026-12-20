# Human review of the BLINCS flat certificate

**M2 proposal. Flat only. Recursion excluded.** The [decision brief](../REVIEW.md) is the starting point. The [public browser](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/) and [Verso manual](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/manual/) are two views of the same record. The original release starts with every human decision pending.

## How to read a question

1. Read the ordinary-language question in [packets.toml](packets.toml). Check the claim against the intended Crosslink behaviour. Record any assumption that is missing, even if all current tests pass.
2. Follow the first declaration to its pinned Lean source and inspect its elaborated statement. Check the quantifiers and the order of the arguments. For definitions and data types inspect the defining equations, fields and constructors. Follow the other named declarations and transitive dependencies as needed. The displayed Lean type is a reading aid. The exact kernel expression is available alongside it.
3. Inspect the trust assumptions, external library imports and open obligations. Look separately at the formal result, implementation coverage, human judgment of the statement and evidence for the current build.
4. Match the reviewed source revision and both fingerprints against the [lock](register.json). Reproduce the official build for that source. Record human feedback outside the generated files, then append the decision as described below.

An **open** packet identifies a goal without claiming a construction. A **definition** describes a mathematical object. A **conditional** packet proves an implication with important remaining premises. A **proved** packet means that the specified theorem was checked with its stated hypotheses. These labels classify the primary declaration. They do not assert that all the goals mentioned in a packet have been discharged. A pilot theorem applies to the extracted roster function for its specified inputs. The remaining production code is outside that theorem.

### Trace a dependency

Use **Trace dependencies** on a question to see just that question's named declarations, their transitive meanings and the additional proof evidence. The catalogue role on the main index instead reflects all questions together. The [comparison with the baseline](../CROSSWALK.md) explains the original module labels.

Open a declaration and choose a question in **Review dependencies**. The browser shows a shortest path through local Lean names and labels each step by the type, definition or proof term which mentions the next name. Meaning paths use only types and definitions. A proof-only path crosses at least one proof edge. Different paths can lead to the same declaration. The URL remembers the question when you share it. Assumptions, recorded axioms, tool versions and build inputs can also affect a fingerprint. Check these separately.

## What is locked

| Record | Contents |
| --- | --- |
| [baseline.toml](../baseline.toml) | Original 39 modules, declarations digest, proof and public input digests, upstream patches and recorded performance profile. |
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
* Each `[[decisions]]` entry requires the question `id`, reviewer `person`, `decision` (`"reviewed"` or `"withdrawn"`), quoted ISO calendar `date`, full 40-character `source` commit, 64-character `meaning` and `evidence` digests, HTTPS `record` of the review, and a nonempty `note`. Copy the values from `source`, `packets[ID].meaningHash` and `packets[ID].evidenceHash` in the reviewed lock. Independently check the external record and that commit. All of this material becomes public.
* Append to each question in date order. Withdrawals must match the active review's revision and fingerprints. Retain the old entries. The tool checks for removed appointments and history against the existing lock and the committed copy at HEAD before a refresh. Inspect the diff against the previous trusted release as part of code review.

No active decision yields `pending`. A changed meaning yields `stale`. A matching meaning yields `reviewed` with separate current or changed evidence. A withdrawal returns the question to `pending`. Refreshing evidence cannot grant a human decision.

## Reproduce and publish

Run the [combined official check](../README.md#reproduce-the-combined-check) from a clean checkout. From `pq-fat-pointer/verification`, use the resulting absolute replay path in `$replay`. These commands check a published lock without rewriting it.

```bash
python3 -B -m unittest register.test_register dashboard.test_render
python3 -B -m register "$replay"
python3 -B -m dashboard "$replay" --out "$out"
```

The destination `$out` must be new. Serve it over HTTP on loopback for local testing. With Playwright and Chromium available, run `node dashboard/browser-test.cjs "$out" "$screens"`. Deploy the contents at `/verification/` only after checking the register and the static links, reading the diff and checking desktop and mobile behaviour. The renderer validates term hashes, links and the manual before returning successfully.

A short build accepts `python3 -B -m register "$replay" --preview` for local inspection. To produce a new lock, commit the exact proof inputs first. Run a full official replay. Use the full revision of the tested source below, then review the changed questions, public surface and history before committing either generated file.

```bash
python3 -B -m register "$replay" --source "$revision" --write
python3 -B -m register "$replay"
git diff -- register/register.json register/surface.tsv
```

Register generation requires matching input snapshots from before the build and after the export, successful kernel and axiom audits, a matching extraction and Rust agreement records, and both full signed votes for a public release. The dashboard command independently reconstructs and compares the register. The scripts never publish or push on their own.
