# Verification browser · 22 December 2026

The [review overview](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/) distinguishes three questions. What has the project owner agreed to require? What has Lean proved? Which statements and assumptions have designated reviewers checked?

* The [eight M2 decisions](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#decision) reflect the [accepted scope](../profiles/SUITES.md). The original recommendations and downloadable manual remain available as historical review material.
* The [nine M3 requirements](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules) follow the [protocol record](../protocol/REVIEW.md). Their arrows suggest an order of review. All nine requirements were agreed. Their formal audits and protocol adoption remain pending. [Perfect completeness](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules/M3-07) with 17-bit grinding and [honest attribution on forwarded copies](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules/M3-08) remain open.
* The [M2 Lean graph](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules/lean) includes all 58 questions. The original formal statuses are 22 proved, 16 conditional, nine definitions and 11 open. All 58 human audits remain pending. Only a designated reviewer can approve a declaration. This historical M2 register excluded recursion.

* The [recursion graph](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules/recursion) follows the [14 requirements](../recursion/REVIEW.md) for full verification of two flat proofs. The arrows suggest a review order. All seven technical audits remain open.
* The [current work page](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#current) separates the target, model, Rust correspondence, tests, assumptions and platform. Its 35 evidence entries cover verifier checks and tests, alongside seven individual Metal questions. Search by keyword or filter by evidence scope. See the [pair relation](../compact/v5/FULL.md) for the precise scope of the checked theorems. The full parent and the earlier partial merge have separate proofs and measurements.

## Reviewing the change to M3-08

The current requirement is protection against false attribution to honest signers. Extraction is an optional argument. No recipient needs an issuance history.

[When Bob forwards Alice’s proof](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules/M3-08) lets the reader change what the experiment established before submission. The [decision table](../protocol/issued-only/cases.tsv) contains 28 variants for each of eight public pairs. The browser offers 13 examples. The generator rejects a missing, duplicate or inconsistent decision in any fixture. These are tests of an earlier extraction rule. Both verifier implementations still need a proof of correspondence.

The [historical extraction guide](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#issued/M3-08) groups all 84 outputs of [the Lean review script](../protocol/issued-only/IssuedAudit.lean) by subject. The generator checks the command names, order, complete coverage and source files. Each entry shows the actual [stock Lean text](../protocol/issued-only/declarations.txt) and its line numbers. Follow [earlier issuance](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#issued/SEC-02), [the relay example](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#issued/THR-10) and [verifier agreement](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#issued/THR-05) to see where the old `strict` requirement changed. The eleven affected M2 packets link back to this guide. Their audit status, original worksheets and declaration fingerprints are unchanged.

[Comparing the two rules](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#issued/SEC-04) separates the question about one delivery from the guarantee over a whole set of possible inputs. The controls vary whether the same program can receive an uncredited copy, whether its costs fit, and whether the joint output law is unchanged. The [accounting checks](../protocol/issued-only/inbox.tsv) cover 48 examples of the inbox model, including a failed call and sizes on either side of the proof limit. The figures are model inputs. They do not measure the cost of a physical extractor.

The [earlier studies](../protocol/README.md) document the nonce search, relay, verifier replay and proving requests. The second M3-08 control uses the [overlap table](../protocol/issuance/joins.tsv) to show how two signed requests with 768 signers in common can cover all 1,024 selected keys.

## Apple Metal evidence

The [evidence page](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#evidence) links the separate [M7 plan](../METAL.md), [seven review groups](../metal/README.md#audit-queue), [stock statements](../metal/declarations.txt) and [replay](../metal/replay.txt). These cover one BLAKE3 dispatch under explicit hypotheses. The full GPU path, fallback and the other eight entry points remain open. The original 58 review questions and their graph are unchanged.

## What a Lean arrow means

Each node stands for its question's primary declaration, the first root. Start at each primary declaration and follow local references from types, definition bodies and proofs. Stop each path at the next primary. Draw an arrow from that prerequisite to the starting declaration. The generator repeats the calculation in reverse using the individual term files and requires exact agreement. This produces 266 links. Additional named roots in an audit packet are accessible through **Trace dependencies**.

The overview draws 91 arrows after removing shortcuts that have another path. Selecting a node highlights prerequisites in blue and dependents in orange. **Direct links** shows the full set of immediate neighbours, including shortcuts. **Reset** restores the overview. The chooser, node buttons and navigation links also work with the keyboard. Selected views can be bookmarked, for example [SEC-01](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules/SEC-01/direct).

## Rebuild and check the browser

1. In the [original M2 release checkout](https://github.com/ShieldedLabs/crosslink_monolith/tree/c3c4fbdbac238bd60250e15542541b31ed23af4a/pq-fat-pointer/verification), follow the [full reproduction instructions](../README.md#reproduce-the-published-release-in-one-command). Keep the absolute path to `$run/full/verification` in the `m2` variable. A saved output with the same recorded checksum also works.
2. To reproduce the published browser checksum, return to `pq-fat-pointer/verification` at [the browser release revision](https://github.com/ShieldedLabs/crosslink_monolith/tree/80c0f8cadb454818e7116d3bee6ab8ce32f998e0/pq-fat-pointer/verification). Use a new output directory.

```bash
output=$(mktemp -d)
python3 -B -m unittest dashboard.test_render dashboard.test_progress
python3 -B -m dashboard.progress "$m2" --out "$output/verification"
python3 -B -m dashboard.checksums "$output/verification" \
    --expect 4fbd94717ee3194d70904252459f57ff70a39b1c3bb028875e13eb9ccddcf9d7
```

The generator checks the input against the original [M2 release digests](../RESULTS.md#reproduction-record) before copying any files. It compares the audit fields with this checkout, checks the pinned design records against the summaries and resolves the source references. The published register keeps its original bytes. It changes the page, stylesheet and navigation script and adds the graph, its data file and the original checksums. All other artifacts, including 5,844 Lean terms, the signed examples table, all worksheets, their ZIP and the manual, must be identical. The refreshed checksum covers both the old evidence and the new interface. This is a presentation check. The [protocol replay](../protocol/README.md), [feasibility replay](../protocol/feasibility/README.md), [relay study](../protocol/relay/README.md), [public verifier comparison](../protocol/public-access/README.md), [proving request checks](../protocol/issuance/README.md) and [issuedOnly replay](../protocol/issued-only/README.md#reproduction) have their own instructions.

| File | SHA-256 |
| --- | --- |
| Original `m2-checksums.txt` | `c80d6aba6fa522a11b982bc52aa2315448837f245e3ec3ac3d5cc96db713765c` |
| Unchanged `register.json` | `e74b6ed06ff8f18f46273df35bd80bc0bc0390cb3d136442698b524a905a6249` |
| Added `progress.json` | `91a4b2711dc29a8d752664f5986ca0a7f4c8678f755794c357b854d53490c621` |
| Current `checksums.txt` | `4fbd94717ee3194d70904252459f57ff70a39b1c3bb028875e13eb9ccddcf9d7` |

The browser tests require `playwright-core` and compatible Chromium and Firefox installations. Use `CHROMIUM_BIN` and `FIREFOX_BIN` to specify executable paths if needed.

```bash
node dashboard/browser-test.cjs "$output/verification"
REVIEW_BROWSER=firefox node dashboard/browser-test.cjs "$output/verification"
```

Both browsers passed on 22 December. The tests cover all three graphs, the status page, the Metal bookmarks, the 13 history choices, all 84 printed statements, all eight combinations of the three conditions for comparing the rules, the relay and verifier examples, all four settings of the proving request controls, the grinding decision, direct links, reset, evidence links, declaration paths, mismatched cached files, all 389 example cases and the manual. They include 1,380, 810, 650, 390 and 320 pixel viewports.
