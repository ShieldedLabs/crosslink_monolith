# Rechecking the 505 review declarations

**Flat M2 supplement. Recursion excluded. Human review pending.** The [published release](https://github.com/ShieldedLabs/crosslink_monolith/blob/c3c4fbdbac238bd60250e15542541b31ed23af4a/pq-fat-pointer/verification/RESULTS.md) and this proof experiment use different proof terms. The experiment leaves the release, register, formal library and production code untouched.

The [original export](coverage.json) contains the 505 distinct names that anchor 58 review questions, together with the dependencies supplied by Lean. The names comprise 294 theorems, 175 definitions and 36 inductive types. The dependency set uses only `propext`, `Quot.sound` and `Classical.choice` as axioms. An export includes upstream code and omits local declarations outside the selected closure. Its record count therefore differs from the inventory of 5,844 local declarations.

## Results

| Check | Published proof terms | [Alternative proof terms](alternate.json) |
| --- | --- | --- |
| Official `leanchecker --fresh -v Replay` on both local projects and imports | Passed | Passed |
| `leanchecker --from-export` | Accepted | Accepted |
| `leanchecker-paranoid --from-export` | Accepted | Accepted |
| `lean4lean --import` | Accepted | Accepted |
| `nanoda_bin` with the three allowed axioms | Accepted | Accepted |
| `con-ron --verified --jobs=2` | Exhausted reduction budget | Accepted |
| `con-leche --verified --jobs=2` | Exhausted reduction budget | Accepted |

These are six invocations of tools in one x86-64 Linux Lean 4.35.0 distribution. They share inputs and parts of the toolchain. The [binary hashes](binaries.json) identify the builds used here. Exit status 3 with the two recorded fuel diagnostics counts as incomplete. Other unexpected nonzero exits stop the check. A resource limit gives no verdict on the theorem.

The two incomplete runs both reported `whnfCore` at `ApplicationTrace.identity_eval`. On [separate question exports](per-question.tsv) both accepted 55 of 58, covering 466 distinct names. The three affected groups were ENC-03, HASH-04 and HASH-08. Of the [remaining 39 names](individual.tsv), 31 passed individually. Both tools accepted [one export selecting all 497](combined.tsv). The remaining eight share the same dependency.

| Module | Affected names |
| --- | --- |
| `ApplicationTrace` | `identity_eval` |
| `FlatTrace` | `constraints_iff`, `unique_iff`, `full`, `full_nonempty` |
| `FlatSpec.Disclosed` | `trace_iff` |
| `Blake3Application` | `flat`, `valid` |

The original [proof](../../formal/ApplicationTrace.lean) ends by reducing the concrete vote computation. The [alternative](identity.lean.in) first proves that a 76-byte input takes two blocks under the specified flags, for an arbitrary key. It applies this equality to the vote. This avoids reducing the whole vote expression in the final equality. The flag values are derived in the proof. All six tools accepted the resulting export. Both limited tools also completed [the three separate exports](retry.tsv).

As a control, all six tools accepted an export of `Nat.add_zero` and `trivial` from `Init`. Replacing just the proof value of `trivial` with the term for `Nat.add_zero` produced six nonzero exits. Four tools reported type errors directly. On this deliberately ill-typed control, `nanoda_bin` panicked and `lean4lean` hit its error printer with `LEAN_ABORT_ON_PANIC=1`. Allowing its usual error handling showed the type mismatch. An abort supplies no rejection proof.

## Scope of the comparison

[The comparison](compare.py) starts from a checked release and a separately built alternative. It compares the copied Lean sources and manifests, extraction record, joint audit, fresh replay log, disclosed votes and roster results. It requires all 11 Rust comparisons to pass. Both full 1,024-signature batches are among the disclosed cases. The alternative run does not repeat the entire signing or admission suite and cannot produce a release receipt.

All 5,844 original local declarations retained their kernel statements and axiom lists. Exactly one proof body changed, `ApplicationTrace.identity_eval`. The new inventory adds one private simplification theorem, bringing its total to 5,845. Lean's printed declarations and axiom reports for the 505 names were byte-identical. All 58 meaning fingerprints were recomputed under the same assumptions and matched. Only the proof terms reachable from the three questions above changed. A new release using this proof would require a new source revision, a full replay and new evidence fingerprints. It would convey no human approval.

An accepted Lean term establishes its stated proposition under its assumptions. For instance, declaring a security goal as a proposition checks that the goal is well formed. The goal still needs a proof. These results confer no end-to-end coverage of the compact prover, verifier, deployed binaries or their classical or quantum security.

## Reproduce

Use the [release prerequisites](../README.md#reproduce-the-combined-check) in a trusted checkout. Run from `pq-fat-pointer/verification`. Keep the packages, source checkout and build directories in place throughout. The following commands only use local proof inputs after setup. All output directories must be new. The first command after `mktemp` can be omitted if you already have a full M2 replay. In that case set `ref` to its absolute path.

```bash
run=$(mktemp -d)
python3 -B -m dashboard.reproduce "$run/full"
ref="$run/full/replay"
python3 -B -m unittest discover -s diagnostics -t .
python3 -B -m diagnostics.kernels "$ref" "$run/original" --jobs 2 --isolate
```

The final command intentionally exits 2 for the original incomplete result. Check its message and compare all the files below. An argument error also exits 2, so the exit status alone is insufficient. The optional `--isolate` step records both the individual names and the union. If your shell exits on error, run the next block separately.

```bash
for file in coverage.json per-question.tsv individual.tsv combined.tsv binaries.json
do
    cmp "diagnostics/$file" "$run/original/$file" || exit 1
done
bash diagnostics/alternate.sh "$run/alternative"
python3 -B -m diagnostics.compare "$ref" "$run/alternative/replay" "$run/comparison" --jobs 2
cmp diagnostics/alternate.json "$run/comparison/alternate.json"
cmp diagnostics/retry.tsv "$run/comparison/retry.tsv"
```

The [isolated build](alternate.sh) copies sources into a new directory, checks the [pre- and post-edit hashes](rewrite.py), reuses pinned upstream packages, reruns extraction and builds both local projects with stock Lean. The combined check replays all imports in a fresh kernel independent of Leap. The proof template has no path into the compiled release. For an independent check of an already exported file, use `leanchecker --from-export "$run/original/review.ndjson"` from the pinned toolchain. Verify the export digest against `coverage.json` from a trusted revision. An export alone cannot establish its link to particular source files.
