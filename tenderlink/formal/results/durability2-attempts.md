# Durability second-investigation command record

Baseline: `8e27c651f2f5e62a3b6d6bdad14cc30acd4d6f36`.
Tools: Quint 0.35.0; Apalache 0.62.4 build 7954daf; Java 25.
All verification commands used the parent-assigned localhost:8913, shared
`flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock`, and an
individual 590-second timeout (`--kill-after=10s`). Host scheduling times in the
shell headers are UTC; JVM log clock headings are local time (UTC+1).

| Output | Observed result |
|---|---|
| `durability2-typecheck.log` | Initial failed typecheck: pure helpers read `signed`; fixed by using stateful `def`. No proof result. |
| `durability2-typecheck-v2.log` | Successful typecheck, empty standard output. |
| `durability2-induction-v1.log` | Empty: shell command exited 1 after 121 seconds before Quint output. Shared flock acquisition timed out; no verification was performed. |
| `durability2-induction-v2.log` | Exit 1. Initialization checked, but preservation initializer translation failed (`signed is used before it is assigned`). Added explicit finite domains and put typing before predicates. Not a safety counterexample. |
| `durability2-typecheck-v3.log` | Successful typecheck after finite-domain changes, empty standard output. |
| `durability2-induction-v3.log` | Exit 0, full base/preservation/implication PASS for `durability_ok` (2 heights × 2 rounds × 2 kinds × 3 values including nil), 172771ms reported by Quint. |
| `durability2-tests.log` | Fresh typechecks of durability.qnt and durability2.qnt; 12 positive/disabled-action witnesses + 3 negative-control witnesses pass. |
| `durability2-tests-h2r2.log` | Extra 3-height/3-round witness passes: nonnil1, nil, nonnil2 precommits with intervening crashes; then distinct choices at heights1 and2. |
| `durability2-tests-h2r2-v2.log` | Both larger-instance witnesses pass; the added prepared-retirement witness exhibits the broad safety model's lock-origin refinement gap, not a Rust defect. |
| `durability2-induction-h2r2.log` | EXIT=124 at 590 seconds during preservation; NOT a proof pass. No owned verifier/JVM remained afterward. No relaunch. |
| `durability2-authority-tests.log` | First four authority witnesses pass; initial sequencing guard expressed via authority history, subsequently replaced by executable-image equality. |
| `durability2-authority-tests-v2.log` | Four authority witnesses pass with the final executable-image sequencing condition. |
| `durability2-authority-tests-v3.log` | Five witnesses pass including deliberately bypassing that sequencing condition and exposing durable-lock origin loss. |
| `durability2-authority-tests-v4.log` | Six witnesses pass; added bounded current-intent forgetting across round/height retirement with authorization history retained and no actual signatures required. |
| `durability2-authority-induction.log` | Full base/preservation/AuthoritySafety implication PASS, 54 invariant clauses; EXIT=0; 166786ms. Bounds: two heights, two rounds, two kinds, nil plus two nonnil values. Queried protocol/invariant definitions remained unchanged; later source additions were test-only witnesses and their isolated negative helper. |

The pre-proof six-minute shared-host fairness hold was honored: v3's shell
header is 14:10:13Z. It supplied `JAVA_OPTS=-Xmx4G`; inspection of the launcher
showed the actual heap bound comes from its default `JVM_ARGS=-Xmx4096m`
(the launcher reads `JVM_ARGS`, not `JAVA_OPTS`).
The larger-instance command additionally supplies the JVM-recognized
`_JAVA_OPTIONS='-Xmx4G -XX:ActiveProcessorCount=2'`; its observed running Java argv
included `-Xmx4096m`. No live network, production Rust mutation, or physical crash
experiment is part of these results. A JVM protobuf dependency warning in the
logs is a tool warning, not an observed model violation.
