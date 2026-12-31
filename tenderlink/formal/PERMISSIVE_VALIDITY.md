# Permissive application-validity coverage extension

This is a **local abstract-model coverage correction**, not a production safety
finding, attack reproduction, exhaustive check, induction result, or Rust
refinement proof. No production source, frozen model, existing report, or
manifest is changed. The extension is `permissive_validity.qnt`; its deterministic
witnesses are `permissive_validity_tests.qnt`.

## Re-run after the two-answer validity change (#521)

Validity now has two answers (see `tenderlink/PROOF.md`): only Valid (1) is
final, and Invalid (2, "no") may be asked again and become Valid. Abstract
status 0 is no longer an answer. It is the install-time host check in flight
(`Engine::asking`), which Rust stores as Invalid. `validate` and
`validatePending` now accept a no or an unanswered reference (status != 1), and
they reject an answer of 0. The deterministic suite gained four cases and lost
two, now 30 per configuration. The counts below are from re-running every
command in "Reproduction" on 2026-12-11 with Quint 0.35.0 against the changed
model and source. `results/permissive-validity-static-check.log` was **not**
re-run: it records the earlier unchanged-file check. The re-run replaced
`permissive-validity-regression-final.log`, `-sampling-equal-detailed.log`,
`-sampling-weighted.log` and `-continuations-final.log`. Every other
`results/permissive-validity-*.log` is pre-#521 history of the three-state model.

## Observed checks

* **PASS:** all three new Quint files typecheck with Quint 0.35.0.
* **PASS:** 30 deterministic cases under equal weights and the same 30 under
  unequal weights: **60 passing cases**, seed 1, one sample per case. This
  includes reachable decisions, not just disabled-action controls. Complete
  final output is `results/permissive-validity-regression-final.log`.
* **PASS:** original safety **and** transition-correspondence assertions on
  **2,000 sampled traces**, 1,000 per configuration, each exactly 150 transitions
  (151 states). Equal seed `292801`; unequal seed `292802`. No violation found.
  This is bounded random sampling, not exhaustive verification or induction.
* **Before #521 only (not re-run):** normalized transition-monitor predicate
  text matched the frozen correspondence monitor; all tracked files were
  unchanged and the three source pins matched
  (`results/permissive-validity-static-check.log`). The source pins are now
  re-recorded for the changed source.

| Sampling configuration | False-negative SLOT/PEND observed | Invalid→Valid unchanged SLOT observed | Decision observed |
|---|---:|---:|---:|
| Equal `[1,1,1,1]` | 627 / 1,000 | 620 / 1,000 | **0 / 1,000** |
| Unequal `[2,3,2,2]` | 574 / 1,000 | 572 / 1,000 | **0 / 1,000** |

The random runs **did not reach a decision**; their warning is preserved, not
counted as a decision-coverage pass. Actual decisions are reached by the
separate deterministic witnesses. Counters are non-stopping observations, not
invariant guards. Detailed output is in
`results/permissive-validity-sampling-equal-detailed.log` and
`results/permissive-validity-sampling-weighted.log`.
The equal batch was repeated with the **same seed** solely to enable verbosity-2
observation counters; it is counted once, not as additional independent traces.
The older verbosity-1 run is retained in
`results/permissive-validity-sampling-equal.log`.
The deprecated `--witnesses` warning is retained too; those counters
do not stop the run early as `--observation` would.

### Replayed-prefix continuations — separately counted

**PASS:** another **400 seeded continuations**, 200 equal (seed `292901`) and
200 unequal (seed `292902`), each with **100 additional unfiltered `fullStep`
transitions**, checking original safety and correspondence after every boundary.
These 40,000 post-prefix transitions are **not** included in the 2,000
unconditioned-sampling total. Check actions add assertion-only stutters; they
are not protocol transitions and do not filter the random action choices.

`permissive_validity_continuations.qnt` replays the existing concrete
`falseInvalidPendingThenSeparateValidCopyDecidesTest` **for every sample**:
actual PV and PC signatures/certificates are produced, nodes 1 and 2 lock value
1, and node 3 receives false-Invalid PEND, resolves a separately Valid copy, and
actually decides 1. An assertion checks those prefix outcomes before
`100.reps(_ => checkedContinuationStep)`. There is no assigned assumed-safe
state. `checkedContinuationStep` is precisely the same wrapper `step` followed
by `check(checked)`, so a violation fails the test rather than disabling a step.
The domain uses rounds `0..4`, as the replayed deterministic prefix does.
Results are in `results/permissive-validity-continuations-final.log`.

The first continuation typecheck exposed Quint's non-transitive export rule:
names imported into the case module were not automatically exported again.
`results/permissive-validity-continuations.log` retains that failure. Two small
explicit helper exports in the case module bind the checks/step to the **same
state instance** as the imported prefix; no duplicate model instance or custom
runner was introduced.

## Why add it

The documented application premise is one-way: a successful `Valid` verdict
implies an objectively valid body. It does **not** require an application to
recognize every valid body immediately, or prevent false `Invalid` verdicts.
The frozen `engine.qnt:60–61` accidentally requires an `Invalid` body to be
objectively invalid. Its receive action (`:144–160`) also upgrades only PEND
from a separately validated same-ID copy, whereas Rust upgrades current SLOT
as well, even if the delivered header cannot replace that slot.

The new predicate is exactly:

```quint
status == 0 or status == 2 or (status == 1 and detail::VALID.contains(v))
```

`0` is an unanswered install (its check is in flight), `1` Valid, `2` Invalid
("no", not final). IDs `1,2` are objectively valid;
ID `3` is objectively invalid. Nil (`0`) is not a body ID.

## Additive construction and guards

The wrapper imports the frozen parameterized `engine` module and updates its
qualified state. It does not copy the consensus model. `fullStep` is literally
`any { detail::fullStep, additionalStep, additionalFrame }`: all original
full-step branches remain, including their original restrictions. Added branches
supply the four new validity-bearing methods and a frame driver with the same
bounded input domains. This is a source-level additive construction, **not a
proved semantic-history inclusion theorem**.

All voting, timeout, lock, polka, row, header replacement and decision methods
remain imported unchanged. In particular, body resolution does not authorize a
new header, set `justified`, remove a lock, invent a certificate, bypass a
current-phase guard, or let an invalid body receive a successful Valid verdict.
The receive guards still require authenticated header history, authenticated
packet records, packet length at most `N+1`, and an actual per-frame older-polka
quorum for form A. The DEC action still requires an actual any-round precommit
certificate. The new frame driver is bounded to at most four members, just as
the original is.

### Four methods compared with Rust

| New method | Frozen model difference and Rust correspondence |
|---|---|
| `receive` | Uses the one-way predicate. Resolves matching retained SLOT/PEND on fresh Valid **before** jump/merge, following `src/engine/core.rs:272–279,493–515`; then delegates to the unchanged `mergePacket` and `mergeHeader`. A different exact signature, old round, or future round may resolve a body without being adopted. Invalid does not propagate by body ID. |
| `receiveDecision` | Uses the one-way predicate. Existing PEND causes `pin` to call `resolve_id` for matching SLOT/PEND (`:479–482`). With no PEND, exact retained SLOT reuse follows `install` (`:455–476`): a fresh Valid can upgrade it, but a fresh Invalid cannot overwrite its determinate status. Otherwise PEND is installed with the fresh status. |
| `validate` | An abstract current-slot callback answers 1 or 2; it can answer Invalid even for valid body IDs. A successful Valid also resolves matching PEND. The `status != 1` guard (only Valid is final, #521) lets a no be asked again and upgraded to Valid, and still rejects Valid → Invalid (`validity_inner`). |
| `validatePending` | Same rule for a PEND that is unanswered or no; a successful Valid also resolves matching SLOT. |

`validity_inner` permits a repeated callback with the same verdict (a repeated
no is now also a legal re-ask); that has no new abstract effect. The negative
callback tests exercise Valid → Invalid and an answer of 0.

## Assertions and observations

The original complete `detail::safety` predicate is checked without weakening.
The transition-correspondence predicates from `correspondence.qnt:13–75` are
copied onto this imported state and checked after all original and new actions.
They check new PV/PC provenance and kernel permission, monotone signed history,
round monotonicity, lock preservation outside nonnil PC, and actual prior DEC
certificates. `checked = correspondence and safety` is an invariant passed to
the simulator, **never an action guard**. The monitor is a model-to-kernel
observation, not a mechanical Rust correspondence proof.

Deterministic witnesses cover false-negative initial receipt, SLOT and PEND
callbacks, nil PV, contradictory-callback rejection, fresh same-ID upgrades
from old/future/exact-different unadopted headers, actual decisions after such
upgrades, SLOT/PEND cross-resolution, exact retained-slot installation, unchanged
locks through nil votes and recovery, and invalid-body controls. Failed-action
tests establish the specific disabled abstract action; they are not fabricated
production inputs. Invalid-body/Valid-verdict rejection enforces the **sound
host premise in the model**; it is not evidence that Rust independently detects
an unsound host callback. The invalid-body decision control also has no valid
PEND certificate: it does not claim to reach an objectively invalid certificate.

The first witness attempt incorrectly used future round 3 for faulty leader 0
in a four-member roster. Those three disabled-header failures are retained in
`results/permissive-validity-tests.log`; the corrected witnesses use round 4,
whose leader really is key 0. No authentication or header guard was relaxed.
The initial qualified-name typecheck failure and successful corrected typecheck
are likewise retained.

Independent read-only review of the four new actions against the Rust methods
agreed with the ordinary pre-jump resolution and the DEC install/early-return
distinctions. It also identified the physical alias/VC limitations below; that
review did not execute tests and is not a refinement certificate. Its exact
received text is retained in `results/permissive-validity-review.log`.

## Remaining abstraction boundary

* VC contains only already-valid value/round metadata, not a separately mutable
  physical proposal body. `resolve_id`'s VC scan is therefore abstracted.
* SLOT and PEND have separate status fields. Physical shared-region aliasing,
  generation-tag freshness, body allocation, and storage/durability cuts remain
  outside this wrapper. Exact SLOT reuse by DEC is modeled explicitly, but this
  does not establish complete region-alias/status correspondence.
* Original branches are deliberately retained even where their status behavior
  is coarser than Rust (notably first DEC installation). This is an additive
  safety-coverage exercise, not a claim that every abstract transition is a Rust
  transition or that every Rust history is represented.
* The monitor only observes the abstract retained-evidence model. No source
  extraction, machine-checked refinement, unbounded proof, host-validity proof,
  cryptographic proof, liveness claim, or network delivery guarantee is added.

## Reproduction and evidence

Use the already installed Quint 0.35.0 executable; no package installation or
model-checker server is needed. Run from repository root:

```sh
Q=/home/sam/dev/crosslink_monolith/tenderlink/formal/node_modules/.bin/quint
$Q typecheck tenderlink/formal/permissive_validity.qnt
$Q typecheck tenderlink/formal/permissive_validity_tests.qnt
$Q typecheck tenderlink/formal/permissive_validity_continuations.qnt
$Q test tenderlink/formal/permissive_validity_tests.qnt \
  --main permissiveValidityTests --max-samples 1 --seed 1 --verbosity 2
$Q test tenderlink/formal/permissive_validity_tests.qnt \
  --main permissiveValidityWeightedTests --max-samples 1 --seed 1 --verbosity 2
$Q run tenderlink/formal/permissive_validity.qnt --main permissiveEqual \
  --init init --step step --invariant checked --max-samples 1000 \
  --max-steps 150 --seed 292801 --n-threads 1 --verbosity 2 \
  --witnesses falseNegative revalidatedSlot someDecision
$Q run tenderlink/formal/permissive_validity.qnt --main permissiveWeighted \
  --init init --step step --invariant checked --max-samples 1000 \
  --max-steps 150 --seed 292802 --n-threads 1 --verbosity 2 \
  --witnesses falseNegative revalidatedSlot someDecision
$Q test tenderlink/formal/permissive_validity_continuations.qnt \
  --main permissiveContinuationsEqual --match 'certifiedRandomContinuationTest$' \
  --max-samples 200 --seed 292901 --verbosity 2
$Q test tenderlink/formal/permissive_validity_continuations.qnt \
  --main permissiveContinuationsWeighted --match 'certifiedRandomContinuationTest$' \
  --max-samples 200 --seed 292902 --verbosity 2
```

Resource admission for the recorded runs uses the shared memory/performance
lock, at most two worker threads, a memory cap, and a 590-second timeout plus a
10-second kill grace per heavy run. Equal weights are `[1,1,1,1]`; weighted
weights are `[2,3,2,2]`. Both have faulty key 0, rounds `0..3` for sampling,
strict faulty weight below one third, nil plus three body IDs, and valid IDs
`1,2`. Deterministic future-header witnesses use rounds `0..4`.

Frozen source SHA-256 pins are `results/permissive-validity-source.sha256`.
All new model/report/log pins are `results/permissive-validity-SHA256SUMS`;
verify from repository root with:

```sh
sha256sum -c tenderlink/formal/results/permissive-validity-SHA256SUMS
sha256sum -c tenderlink/formal/results/permissive-validity-source.sha256
```

Only new extension evidence is added; existing frozen manifests stay unchanged.
The #521 re-run re-recorded both of this extension's manifests.
