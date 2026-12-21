# Verification browser · 21 December 2026

The [review overview](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/) distinguishes three questions. What has the project owner agreed to require? What has Lean proved? Which statements and assumptions have designated reviewers checked?

* The [eight M2 decisions](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#decision) reflect the [accepted scope](../profiles/SUITES.md). The original recommendations and downloadable manual remain available as historical review material.
* The [nine M3 requirements](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules) follow the [protocol record](../protocol/REVIEW.md). Their arrows suggest an order of review. The details link to the Lean sources, open obligations and relevant M2 questions. All nine requirements were agreed. Their formal audits remain pending. [Completeness](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules/M3-07) and [extraction on copies](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules/M3-08) remain open. The [feasibility study](../protocol/feasibility/README.md) covers the nonce search and sampling. The [relay study](../protocol/relay/README.md) distinguishes visible proving requests from pre-existing public certificates. The [verifier replay study](../protocol/public-access/README.md) shows how one public read can reproduce the answers with explicit replay costs. The [proving request study](../protocol/issuance/README.md) explains the extra access a managed service has. The M3-08 controls show how two earlier signed inputs with 768 signers in common cover 1,024 target keys. The diagram uses the pinned [overlap table](../protocol/issuance/joins.tsv). Keep 17-bit grinding and strict extraction. Adoption is open.
* The [M2 Lean graph](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules/lean) includes all 58 questions. The original formal statuses are 22 proved, 16 conditional, nine definitions and 11 open. All 58 human audits remain pending. Only a designated reviewer can approve a declaration. Recursion is excluded.

## What a Lean arrow means

Each node stands for its question's primary declaration, the first root. Start at each primary declaration and follow local references from types, definition bodies and proofs. Stop each path at the next primary. Draw an arrow from that prerequisite to the starting declaration. The generator repeats the calculation in reverse using the individual term files and requires exact agreement. This produces 266 links. Additional named roots in an audit packet are accessible through **Trace dependencies**.

The overview draws 91 arrows after removing shortcuts that have another path. Selecting a node highlights prerequisites in blue and dependents in orange. **Direct links** shows the full set of immediate neighbours, including shortcuts. **Reset** restores the overview. The chooser, node buttons and navigation links also work with the keyboard. Selected views can be bookmarked, for example [SEC-01](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules/SEC-01/direct).

## Rebuild and check the browser

1. In the [original M2 release checkout](https://github.com/ShieldedLabs/crosslink_monolith/tree/c3c4fbdbac238bd60250e15542541b31ed23af4a/pq-fat-pointer/verification), follow the [full reproduction instructions](../README.md#reproduce-the-published-release-in-one-command). Keep the absolute path to `$run/full/verification` in the `m2` variable. A saved output with the same recorded checksum also works.
2. Return to `pq-fat-pointer/verification` at the revision containing this document. Use a new output directory.

```bash
output=$(mktemp -d)
python3 -B -m unittest dashboard.test_render dashboard.test_progress
python3 -B -m dashboard.progress "$m2" --out "$output/verification"
python3 -B -m dashboard.checksums "$output/verification" \
    --expect 4a558beffc56f320e0e73adcab4b63f66e591f817923c2199dc3195cd6dad1b9
```

The generator checks the input against the original [M2 release digests](../RESULTS.md#reproduction-record) before copying any files. It verifies that the register matches this checkout, the pinned design records match the summaries and the source references resolve. It changes the page, stylesheet and navigation script and adds the graph, its data file and the original checksums. All other artifacts, including 5,844 Lean terms, the signed examples table, all worksheets, their ZIP and the manual, must be identical. The refreshed checksum covers both the old evidence and the new interface. This is a presentation check. The [protocol replay](../protocol/README.md), [feasibility replay](../protocol/feasibility/README.md), [relay study](../protocol/relay/README.md), [public verifier comparison](../protocol/public-access/README.md) and [proving request checks](../protocol/issuance/README.md) have their own instructions.

| File | SHA-256 |
| --- | --- |
| Original `m2-checksums.txt` | `c80d6aba6fa522a11b982bc52aa2315448837f245e3ec3ac3d5cc96db713765c` |
| Unchanged `register.json` | `e74b6ed06ff8f18f46273df35bd80bc0bc0390cb3d136442698b524a905a6249` |
| Added `progress.json` | `62df28b0e92314380b60510adb599dd076ed01c3e70ce8e7ca26ecb25e482708` |
| Current `checksums.txt` | `4a558beffc56f320e0e73adcab4b63f66e591f817923c2199dc3195cd6dad1b9` |

The browser tests require `playwright-core` and compatible Chromium and Firefox installations. Use `CHROMIUM_BIN` and `FIREFOX_BIN` to specify executable paths if needed.

```bash
node dashboard/browser-test.cjs "$output/verification"
REVIEW_BROWSER=firefox node dashboard/browser-test.cjs "$output/verification"
```

Both browsers passed on 21 December. The tests cover every graph entry, the relay and verifier examples, all four settings of the proving request controls, the grinding decision, direct links, reset, evidence links, declaration paths, mismatched cached files, all 389 example cases and the manual. They include 1,380, 810, 650, 390 and 320 pixel viewports.
