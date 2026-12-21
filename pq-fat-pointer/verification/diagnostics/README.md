# Running the roster model on all 328 cases

**Flat roster admission only. Recursion excluded. Human review pending.** This optional check accompanies the [M2 replay](../RESULTS.md). It changes no reviewed definition, security claim, production code or direct execution count in that release. Neither admission nor this diagnostic authenticates the roster commitment, the hints, the signatures or the proof body.

The Rust model represents a slice using a length-indexed list. Each translated index operation can materialise a list again. The model checks for duplicate keys by comparing pairs. Repeating the conversion in the inner loop makes the largest scans expensive in the interpreter.

[The diagnostic reader](LookupView.lean.in) builds an array once per input. A generated function reads from it. The lengths, cuts and returned regions still use the original slices. [The generator](derive.py) takes the exact extracted source, changes the input readers and gives these definitions separate names. The original extraction stays intact. Lean must prove that the entire result is equal to the original, including failure. The test driver requires a normal result and checks the three returned regions reconstruct the input bytes. The array is eager. Its allocation behaviour is outside the pilot's resource claim.

The independent [proof checker comparison](KERNELS.md) covers the original 505 named declarations and a separate proof experiment. It has no dependency on the cached reader.

## What to inspect

The [official Lean output](declarations.txt) gives the five statements and their axiom sets. All are diagnostic lemmas. The application and verifier goals depend only on the original libraries and have no dependency on this reader. The [main register](../register/README.md) tracks the design questions. This supplement is checked separately and supplies no human verdict.

| Lean name in `LookupView` | Question for a reader |
| --- | --- |
| `cached_eq` | Does replacing a list lookup with a lookup in its array preserve every answer, including out-of-bounds errors? |
| `prefix_eq` | Is the full Aeneas result of the offset computation identical for every pair of slices? |
| `admission_eq` | Does the result of the operation returning the three slices agree, including rejection and failure? |
| `offset_eq` | Does the cached byte adapter equal `RustPilot.execute` for every pair of representable lists? |
| `regions_eq` | Does its byte output equal `RustPilot.executeParts` under just those length premises? |

The two results about slices substitute the first equality and use definitional equality with the pinned translation. The byte adapters then reuse those slice results. The [audit](ViewAudit.lean) checks the axiom dependencies of all declarations in the diagnostic module, including auxiliary definitions. The allowed set is `propext`, `Classical.choice` and `Quot.sound`. The proof relates Lean terms. The compiler, interpreter, extraction, native executable, I/O, file system and test harness remain separate trust boundaries.

## Reproduce

Use a trusted x86-64 Linux checkout containing this directory and the [pinned build prerequisites](../README.md#reproduce-the-combined-check). In `pq-fat-pointer/verification`, keep the full replay workspace in place. The final command uses the replay from the second command. If you already have that replay, reuse its path.

```bash
run=$(mktemp -d)
python3 -B -m dashboard.reproduce "$run/full"
python3 -B -m unittest diagnostics.test_check
python3 -B -m diagnostics.check "$run/full/replay" "$run/reader" --jobs 2
```

The diagnostic command checks the original replay receipt, reruns Charon and Aeneas, compares extraction records and builds a fresh Rust example. It compiles the additional Lean module with the official compiler outside the Leap cache. `leanchecker --fresh -v ViewAudit` replays the joint library and the new module. It runs alongside the interpreter comparisons. The command checks the new [file digests](checksums.txt) after both finish. The number of workers can range from one through four. More workers consume more memory. The large boundary inputs need extra stack in the Lean interpreter.

## Export the five additional equalities

Both diagnostic builds produced the same [export digest](reader.json). The six additional checker invocations described in the [comparison](KERNELS.md) accepted this smaller export. Run these commands after the diagnostic above to reproduce it with the official tools and check it using the default kernel.

```bash
ref="$run/full/replay"
export ELAN_TOOLCHAIN=$(cat ../formal/lean-toolchain)
bin=$(dirname "$(elan which lean)")
LEAN_PATH="$run/reader:$ref/joint:$(cat "$ref/formal/lean.path"):$(cat "$ref/rust/lean.path")" \
    "$bin/leanexport" ViewAudit -- LookupView.admission_eq LookupView.cached_eq \
    LookupView.offset_eq LookupView.prefix_eq LookupView.regions_eq > "$run/reader.ndjson"
sha256sum "$run/reader.ndjson"
"$bin/leanchecker" --from-export "$run/reader.ndjson"
```

## Reading the comparisons

| Evaluation | Accepted | Rejected | Total |
| --- | ---: | ---: | ---: |
| Native Rust and independent Lean, each | 145 | 183 | 328 |
| Original extraction, registered replay | 134 | 178 | 312 |
| Original extraction, additional scans at 63, 64, 65 | 6 | 3 | 9 |
| Equivalent cached reader, including every large scan | 145 | 183 | 328 |

The original model therefore ran directly on 321 distinct inputs. The seven additional large inputs run through the cached reader only on the extracted side. They are the signed height-10 fixture and three synthetic cases at each of 1,023 and 1,024 positions. The synthetic cases use full selection, a sparse strict quorum and an exact two-thirds rejection.

In the generated `cases.tsv`, `replay_direct_offset` comes from the original receipt. The other execution columns contain `reject` or four numbers giving the prefix length, roster length, hint length and remaining length in bytes. `skipped` records an omitted execution. The actual height-10 proof gives `135168 53248 81920 310512`. Inputs are identified by both SHA-256 digests and the case name from the [release table](../register/examples.tsv). The local binary digest in the run log is informative. Native linking depends on the host environment.
