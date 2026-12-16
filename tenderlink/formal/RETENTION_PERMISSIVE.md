# One-sided retained-body validation — issue #428 follow-up

The retained-state model now has an **additive** version in
`retention_permissive.qnt` requiring only sound `Valid` results. A valid body may
be reported `Invalid` or remain `Unknown` forever. The frozen `retention.qnt`
still has its original two-sided oracle; its historical proof/test scope is not
silently enlarged. No production code, voting rule, STP behavior, certificate
admission premise, physical pool bound, or original action is changed.

## Exact change and boundary

`retention_permissive_prepare.py` accepts only the SHA-256-pinned original model.
It changes one verdict expression and the module/import names. The six Python
transform tests include an exact inverse and fail-closed source-drift checks.
The existing `yes` guards on VC, locks and decisions remain. A fresh `Valid`
copy can resolve same-ID retained bodies without replacing their exact headers;
a fresh `Invalid` never propagates. Since #521 only a `Valid` callback latch
rejects a contradictory callback (`yes` -> `no`); a re-asked `no` may become
`yes`, and no callback answers `unknown`. A later separately evaluated fresh `Valid` copy may
repair a false negative. Soundness of that `Valid`, exact identity binding and
the agreed parent/configuration remain required.

This model is a **local resource/authority abstraction**, not a multi-node
agreement proof. It assumes verified certificate admission, whole-image atomic
checkpoint/recovery, nonrollback of acknowledged authority, and the original
publication/ownership contract. Three body positions and four certificate
regions remain fixed. `birth`, exported tags and output history are proof ghosts,
not proposed implementation storage.

## Completed checks

Re-run for #521 on 2026-12-11 (Quint 0.35.0, Lean 4.19.0): the callback guard in
`retention.qnt`, and so in the generated model, now lets a `no` be asked again
and become `yes`; `yes` stays final and no callback answers `unknown`. The
prepare/transform tests, typecheck, deterministic tests, 10,000-trace sampling,
1,000 continuations and the Lean oracle (whose latch lemma now states the
two-answer latch) all passed again, and their logs were replaced.

| Check | Observed result and scope |
|---|---|
| Exact transform | Six Python tests pass; generated output reverses to the original bytes after undoing only the named edits. |
| Quint typecheck | All three new model/test files pass with Quint 0.35.0. |
| Deterministic Quint witnesses | **26 pass** after #521 (25 before): 23 one-sided cases and three controls confirming that the original model really excludes the added false-negative behaviors. Includes reachable lock/PC and decision publication, old-round pending evidence, crash, callback fencing/generation/height, same-ID repair, exact aliases, and body-pool exhaustion. |
| Unconditioned sampling | **10,000 traces**, up to 150 transitions, requested seed 292930, two workers; `safety` has no violation. Model instance: heights 0–1, rounds 0–1, four generations/height, six total acquisitions, values 1–3 with 1–2 valid, two header salts. The log does not count decisions; do not infer decision coverage from it. |
| Prefix continuations | **1,000 samples**, two runs of 500 with requested seed 292931 and 100 random transitions each. One prefix actually repairs, decides and publishes before sampling; the other actually admits a false-negative callback. Every subsequent transition is followed by an `inductive` assertion, never filtered by it. These use rounds 0–2, six generations/height and eight total acquisitions; the other domains are unchanged. |
| Lean oracle algebra | **15 theorem/witness statements pass** with Lean 4.19.0, `--trust=0`, `import Std` only. Printed closures use at most `propext` and `Quot.sound`; no `sorry`, custom axiom or native-decision oracle. |

`retention_permissive_oracle.lean` maps a false `Invalid` to `Unknown` while
preserving every `Valid` and all other fields. It proves oracle inclusion,
valid-guard equivalence, callback-guard implication, local callback/resolve
update commutation, metadata preservation and preservation of an already-held
publication equality. The erasure uses semantic truth as a mathematical
projection; it is not an implementation that discovers unavailable truth.
**These are local lemmas, not a full transition simulation or a proof of the
combined invariant.** In particular equality preservation is one-way; erasure
can merge distinct states. No whole-Quint or Rust refinement theorem is claimed.

## Reproduce

From `tenderlink/formal` with the pinned dependencies installed:

```sh
npm run test:retention-permissive
npm run test:retention-continuations
for f in retention_permissive.qnt retention_permissive_tests.qnt retention_permissive_continuations.qnt; do
  ./node_modules/.bin/quint typecheck "$f"
done
./node_modules/.bin/quint run retention_permissive.qnt \
  --main retention_permissive_ok --invariant safety \
  --max-samples 10000 --max-steps 150 --n-threads 2 --seed 292930 --verbosity 1
lean --trust=0 retention_permissive_oracle.lean
```

Use the shared functional admission lock and bounded timeouts on this shared
host, as in the retained evidence ledger. Logs are
`results/followup-retention-permissive-{tests,typecheck,sampling,continuations,lean}.log`.
The exact local command/tool provenance is in
`results/followup-retention-permissive-environment.log`. Tests and random samples
are not exhaustive checking. Complete detailed/combined invariant preservation,
physical storage correctness, external-validity soundness and the whole-node
correspondence remain open obligations.
