# D28 safety verification above transport

This directory checks the bounded Tenderlink D28 implementation introduced on
`bounded_tenderlink`. The original formal investigation used production baseline
`e1ccfcd53` and was integrated at `0ddcf67ab`. The follow-up below changes host
state admission and startup policy, **not** the consensus voting rules or STP.
No transport proof is attempted.

**The protocol abstractions have substantially stronger safety proofs now, but
the current node is not certified “totally safe.”** Quint is used for finite
models, induction, exhaustive checking, deterministic witnesses, and simulation;
Lean removes important round/value/roster/height bounds; Kani checks selected
unchanged Rust slices at production integer widths. None is a whole-node Rust,
backend, host, or cryptography refinement proof.

### Recheck the Lean proofs

From the repository root, run `python3 -B tenderlink/formal/check_lean.py` with Lean on
the path. To target agreement and its imports, append `unbounded_protocol`. With elan
and an installed Lean 4.35.0, the full command is

```sh
ELAN_TOOLCHAIN=leanprover/lean4:v4.35.0 python3 -B tenderlink/formal/check_lean.py
```

The runner builds fresh modules in import order in a temporary directory. It checks
the existing `#print axioms` reports for dependencies beyond Lean's `propext`,
`Classical.choice` and `Quot.sound`. A missing report or a reported proof hole fails
the run. Read the statement and premises separately from the proof.

**Start with [ASSUMPTIONS.md](ASSUMPTIONS.md)** for the exact safety claims,
minimal structural premises, operational requirements, and remaining duties.
[HOST_AUDIT.md](HOST_AUDIT.md) and the independent
[HOST_REVIEW.md](HOST_REVIEW.md) preserve the **pre-fix baseline findings**, with
line references and source hashes for that baseline. Neither audit demonstrated
a complete consensus fork or conflicting signatures.

## Host voting rule — issue #315

The engine asks its host before every value vote (`Sink::votes_for`): at a
value prevote, and at a prevote quorum before it locks, precommits and takes
the valid value. On a no it does none of those and stays in its step, as if
the proposal or the quorum had not arrived, and the step's timeout votes nil.
It asks again on every later call and never before a decision. See
`../D28-PROOF.md` for the termination premise this adds (M9f).

The rule removes value votes and adds none, so each run of the engine under it
is a run the models already allow, with the withheld vote's messages delayed.
The two source slices that `correspondence_check.py` and
`machine_arithmetic.py` extract from `core.rs` are byte for byte as they were;
the rule sits in front of them.

Checked against the changed source on 2026-12-16 (Windows x86_64):
`correspondence_check.py`, and the fuzz test `votes_for_a_value_only_on_a_yes`
in `tests/d28_public.rs`.

**Not re-run after #315.** Every Quint, Lean and Kani result in `results/`
was produced against the earlier source, and none of the models has a host
that answers no. Their source pins name the older hashes.

## Two-answer validity — issue #521

D28's validity is now yes/no (`Status::{Valid, Invalid}`). Only Valid is
final. An Invalid ("no") is asked again on later ticks, and a node holding the
whole proposal votes on the answer at once. The only wait is the install-time
host check, a volatile mark (`Engine::asking`) that the answer ends, at most 2
rho. Either voting deadline forces nil even while that mark is set.
Old Indeterminate durable records read as Invalid. See
`../D28-PROOF.md` for the changed validity premises (re-asked STRONG M9c, new
M9e) and the weakened termination statement without M9e.

Re-run against the changed source on 2026-12-11 (macOS arm64; Quint 0.35.0,
Lean 4.19.0, Kani 0.68.0). The models and templates that encoded three
statuses were updated first, and the logs were replaced:

* Correspondence guard slices (`correspondence_check.py`): PASS, same counts.
* Receive/timeout slices (`rx_timeout_check.py`): PASS. Two counts moved, see
  RX_TIMEOUT.md.
* Machine arithmetic: extraction tests and 13/13 Kani harnesses PASS.
* Permissive validity (Quint): typecheck, 60 deterministic cases, 2x1,000
  sampled traces and 2x200 continuations PASS.
* Retention (`retention_run.sh test`, 10,000-trace sampling) and permissive
  retention: prepare/transform, tests, sampling, continuations and the Lean
  oracle PASS.

**Not re-run after #521.** Every other result in `results/` was produced
against the earlier source and models, and its source pins name those older
hashes. That includes the frozen base model `d28.qnt`, `detail_refinement.qnt`
and `correspondence.qnt` (which still model the old Invalid latch), the
retention combined/direct/monitor family (which imports `retention.qnt`, now
changed), the durability, composition, validity, signing-order, storage-layout,
adversary and unbounded Lean results, and the static/historical pin
integration checks. Treat them as evidence about the earlier revision. The
change only adds callback transitions (no → yes, which 36/49 then use) and a
bounded hold on one propose-step nil, and safety does not depend on voting for
values, so none is expected to fail. That expectation is argued, not checked.
`results/issue-521-SHA256SUMS` pins exactly what was re-run.

Validator channel (after #521): host validation now runs on a validator thread
behind a one-slot channel (`src/d28/validator.rs`, used by `runtime.rs`; zebra
validates there instead of on its sync thread). `core.rs` and its validity
behaviour, including the hold and its lapse, are unchanged, and no model here
covers the runtime or host plumbing. `d28.rs` gained one module line outside
every extracted slice, so only the correspondence guards (PASS, same counts and
slice hashes) and the machine-arithmetic extraction (generated harness input
byte-identical, extraction tests PASS) were re-run; the 13 Kani harnesses were
not, since their input did not change. Nothing else was re-run for this change.

## Host remediation — issue #428

Tracking: [Build and test bounded Tendermint](https://github.com/ShieldedLabs/crosslink_monolith/issues/428).

1. **Coherent snapshot/roster adoption** (`e7df7d615`, integrated with the startup
   fix at `9946996e4`). `service/write.rs` publishes chain state after depth/BFT
   finalization finishes pruning, including when no nonfinalized chain remains.
   `snapshot_roster` in `new_network/bft.rs` resolves the exact snapshot height and
   its aggregate from one held writer chain or the finalized database. Every live,
   bootstrap, imported and ordinary stored decision must obtain both before
   mutating the chain or publishing a successor roster. Missing state parks or
   refuses the decision; only positively known-empty stake uses ghost carry-forward.
   Permanently dropped BFT retains its separate, stop-gated historical replay for
   PoW references. That fallback is not verified reconstruction of absent historical
   weights and cannot authorize resumed signing or a new BFT successor.
2. **Persistent signing authority.** D28's signing image is the file
   `tenderlink_d28.img`, written through the checksummed journal
   `tenderlink_d28.journal`, beside the seed and under the lock of
   `tenderlink_d28.lock` (`new_network/d28_image.rs`). It is not in the state database, so BFT runs
   with ephemeral state, and deleting the state and resyncing keeps the signing
   history. An ephemeral state restores like a persistent one. D28 starts only
   above `IMPORT_SIGNING_FLOOR`; below it it is held back, not refused.

**Residual operational axiom:** a correct signer preserves its complete latest
acknowledged authority without rollback and has one effective owner per physical
key and overlapping vote scope. Chain resync and an old backup do not recover
unpublished signing choices. After authority loss, the key must not resume in
an overlapping scope; use safely recovered authority or a protocol-authorized
replacement identity/provably disjoint domain. Persistent configuration does not
enforce this against arbitrary operator actions, copied keys or unsafe migrations.
An identity violating this contract counts toward faulty weight for the affected
history, even if the violation is accidental. See `ASSUMPTIONS.md` §§3.D–E.

These changes address the two findings; they do not turn the earlier conditional
proofs into a whole-node safety certificate. Correct staking computation, physical
storage, exclusive key ownership and full Rust correspondence remain obligations.

### Remediation verification

Tested production: `3aa3c7e89` (includes the correction of a test-only import found
by the initial compilation). The exact evidence ledger and commands are in
[`results/host-remediation-validation.log`](results/host-remediation-validation.log).

| Check | Observed result |
|---|---|
| Focused host checks | **28 BFT tests + 1 publication test passed**, including all eight new cases. Initial baseline had 21 BFT tests; the persistent-authority patch had 25. |
| Quint regression | **28 distinct files typechecked; 195 deterministic cases passed**, plus elaboration/generator self-tests. Protocol model inputs are unchanged. |
| Node build check | **`cargo check --locked -p zebrad` passed** with existing warnings. No production node was launched. |
| Tenderlink regression | **389 passed, zero failed**, eight existing ignored and the documented legacy `tests::single_rt` demo excluded. The first command timed out after eight completed targets; every remaining target was rerun to completion, with partial target output excluded from the count. |
| Broad Zebra-state library suite | **Not a clean suite:** 277 passed, **7 failed**, 16 ignored. All seven failing tests also failed when rerun at the unchanged `0ddcf67ab` baseline. They remain unresolved; later Cargo test targets were not reached. |
| Independent source review | No blocking production-semantic defect found. `results/host-fixes-review.log` records its scope and residual assumptions. |

Those initial fixtures test missing/empty lookup behavior, local application boundaries,
startup filtering, recovery wording and empty-state publication. They do **not**
execute complete `store_decision` source dispatch, parking/retry, pruning integration,
or a network fork. Every-source gating and real call-site ordering additionally
have source-review evidence, not a mechanized host-refinement proof. A missing
aggregate may safely stall BFT until correct state is restored; availability is
not guaranteed. Old formal proof inputs/results are unchanged and keep their
original scope. Failed compilation, suite failures and timeout output are retained,
not counted as passes.

### Additional verification after host remediation

The additive [one-sided retained-body model](RETENTION_PERMISSIVE.md) now allows
false `Invalid` results while keeping sound `Valid`, all publication guards and
the original physical bounds. Its **25 deterministic Quint cases**, **10,000
sampled traces**, **1,000 actual-prefix continuations**, six transform self-tests
and **15 local Lean oracle/erasure results** pass. The original retained-state
model and its historical results remain unchanged. This extension does **not**
claim complete combined induction, full transition simulation or Rust refinement.

The storage follow-up removes the former fixed `(1,1)` layout restriction from
source-extracted flush control. **All seven Kani harnesses pass at arbitrary
x86_64 `usize` limits**, with invalid attempted layouts explicitly classified.
The independent parent rerun uses byte-identical generated input and confirms all
**58 semantic assertion sites** succeed (1,868 total checker properties; four
unreachable standard-library panic-formatting checks, no unreachable semantic
assertion). Actual codec/backend correctness and physical durability remain
outside this result. See [STORAGE_LAYOUT.md](STORAGE_LAYOUT.md) and
`results/followup-storage-parent{,-audit}.log`.

**Six additional Rust tests now execute real host control paths**, rather than
only the initial helper-level fixtures: source dispatch/parking/retry and
known-empty behavior, actual constructor admission and restoration policy,
bootstrap retry, nonfinalized snapshot resolution, real Crosslink finalization/
pruning/publication, and stale-read refusal after pruning. They pass in both the
worker run and the independent merged-checkout **34-test BFT regression**.
The broader state-library suite is still **not green: 283 passed, 7 failed,
16 ignored**. Its seven failure names exactly match retained pre-fix baseline
evidence; that baseline was not rerun in this follow-up.
See `results/followup-host-review.log` and `results/followup-host-parent.log`.
These fixtures use owned temporary databases, a no-PoW test network, supplied
preverified blocks and synthetic nonempty stake rows. They start no signer engine
or transport and do not prove physical crash recovery, full startup, nonempty
staking replay, competing-chain/depth-limit pruning or whole-host refinement.

A fresh isolated **20-module Lean rebuild with `--trust=0` passes**, including the
new retained-body oracle lemmas. All 163 printed dependency closures contain only
Lean's standard `propext`, `Classical.choice` and `Quot.sound` axioms; current
source hashes match every checked module. This audits the stated printed theorem
closures, not an enlarged Rust/host theorem. Evidence:
`results/followup-lean-parent{,-audit}.log`. Independent read-only encoding and
host reviews are recorded in `results/followup-independent-reviews.log`.

## Extended investigation — completed checks

| Evidence | Result and exact claim boundary |
|---|---|
| Lean fixed-height agreement | **PASS** for arbitrary natural rounds, arbitrary values and finite weighted rosters; weighted honest intersection is proved from finite sums. Includes certificates observed at different times in one execution. [UNBOUNDED.md](UNBOUNDED.md) |
| Lean adversary-model coverage | **PASS** exact simulation from arbitrary outsider updates/deleted evidence to the all-votes completion, with explicit cumulative compromised-key classification. The cumulative fault bound is still required; a simultaneous-only fault bound is insufficient. [ADVERSARY_MODEL.md](ADVERSARY_MODEL.md) |
| Lean authorization and chain composition | **PASS** for node-local batched authorization barriers and arbitrary-height prefix-authenticated deterministic configuration changes. Actual-signature composition corollaries independently checked. The concrete Rust-to-legal-continuation mapping remains open. [COMPOSITION.md](COMPOSITION.md), [PROOF_REVIEW.md](PROOF_REVIEW.md) |
| Lean external validity | **PASS** for a separate valid-only-PC wrapper with sound application judgments. Embedding preserves agreement; a checked abstract control shows agreement can hold while a body is invalid if judgments are unsound. Host judgment correctness remains unproved. [VALIDITY.md](VALIDITY.md) |
| Quint durable-authority induction | **PASS** with **two competing nonnil values**, two heights, two rounds, two vote kinds; base/preservation/implication for the broad model and the separately fenced authorization wrapper. The larger three-height/three-round attempt timed out and is not a pass. [DURABILITY.md](DURABILITY.md) |
| Lean bounded-current-image durability | **PASS** with arbitrary natural heights/rounds, direct monotone jumps, arbitrary value type and execution length. Derives authorization/signature/publication non-equivocation and durable lock origin/coverage from operational rules; physical storage and full Rust refinement remain outside the proof. [DURABILITY_UNBOUNDED.md](DURABILITY_UNBOUNDED.md) |
| Quint/Lean retention and callback lifetime | **PASS** finite pool/callback inductions; Lean generic pool preservation and unbounded-height/generation callback identity, including all exported tags and overlapping retained acquisitions. Logical pool lemmas are not a whole-node memory bound. [RETENTION.md](RETENTION.md) |
| Combined retained-state induction | **NOT PROVED.** The follow-up completes full/small real base checks and candidate-to-original-safety projection, plus **full-domain callback-monitor preservation through all 19 original alternatives**. This is one conditional component, not closure of the whole candidate. Reduced all-action closure again timed out after four completed State 1 queries; earlier attempts and artificial outside-candidate controls remain retained, not counted as protocol failures. The original two-sided oracle and explicit finite bounds remain. [RETENTION_FOLLOWUP.md](RETENTION_FOLLOWUP.md), historical [RETENTION_COMBINED.md](RETENTION_COMBINED.md) and [RETENTION_MONITOR.md](RETENTION_MONITOR.md) |
| Unbounded weighted arithmetic | **PASS** in Quint/SMT and independently from finite sums in Lean. Honest quorum intersection, not strict honest-quorum availability, is the safety premise. [WEIGHTED_ARITHMETIC.md](WEIGHTED_ARITHMETIC.md) |
| Production-width Rust slices | **13/13 Kani harnesses PASS**, independently rerun, with default overflow/memory/unwinding checks. Four extraction-integrity tests pass. Some structures are bounded to four members; crypto/provenance/storage shims are explicit. [MACHINE_ARITHMETIC.md](MACHINE_ARITHMETIC.md) |
| Source-extracted guard/frame comparisons | **PASS** for the documented finite domains, plus four Quint transition-monitor tests and 1,000 sampled model traces. This is not full Rust refinement. [CORRESPONDENCE.md](CORRESPONDENCE.md) |
| Original detailed-model induction | **NOT PROVED.** The follow-up proves preservation of the complete original candidate, kernel correspondence and decision provenance for **all four voting alternatives**: ready/timeout prevote, polka and nil precommit. Parent independently reran the ready-prevote and polka proofs. Local-group preservation timed out; remaining non-voting transitions are not covered by the voting theorem. Four weighted members, two honest participants, two rounds with honest leaders, two valid nonnil values and the original oracle remain explicit. No postcondition was added as an action guard. [Detailed follow-up](detail_refinement_followup.md), [final frame timeout](detail_refinement_frame_followup.md), historical [DETAIL_REFINEMENT.md](DETAIL_REFINEMENT.md) |
| Evidence/provenance bridge | **10 general Lean lemmas PASS** for authenticated row replacement/pruning, distinct-signer historical certificates, exact-header justification and the PV guard bridge. Source premises are audited, not globally proved. The audit also isolates legacy-key admission and detailed-model coverage qualifications. [EVIDENCE_AUDIT.md](EVIDENCE_AUDIT.md) |
| Permissive validity extension | **52 deterministic cases, 2,000 sampled traces and 2,400 replayed-decision-prefix continuations PASS**. False Invalid and additional same-ID Valid propagation preserve original safety/transition assertions in these runs. The unconditioned samples reached no decisions; every continuation replays a real abstract decision first. The original 400 are in [PERMISSIVE_VALIDITY.md](PERMISSIVE_VALIDITY.md); another 1,000 per configuration use seeds 292911/292912 and 100 subsequent transitions (`results/continuations-extra-equal.log`, `results/continuations-extra-weighted.log`). Tests/sampling, not induction or Rust refinement. |
| Post-drive RX-timeout bridge | **PASS** for an unbounded metadata proof and composed finite checks of unchanged Rust merge/drive/timeout control. Own-column occupancy, row alignment and complete Rust execution correspondence remain explicit duties. [RX_TIMEOUT.md](RX_TIMEOUT.md) |
| Storage layout and flush control | **7/7 Kani harnesses PASS**: all-x86_64-`usize` image-size/region arithmetic, cache/poison predicates and now **arbitrary-limit flush control**, including invalid attempted layouts. The coherent follow-up checks 1,868 assertions with all 58 explicit semantic sites successful. An all-admissible constructive success/failure witness replaces the fixed-layout witness. Exact extracted source is shared with the separately proved arithmetic oracle; codec/backend mocks and physical-durability boundaries remain. Historical fixed-layout results and incomplete attempts are preserved. [STORAGE_LAYOUT.md](STORAGE_LAYOUT.md) |
| Source-extracted signing order | **6/6 Kani harnesses PASS**, independently rerun, plus three extraction tests. New signer invocations follow a full fence and use the exact durable intent; terminal-error continuations stop within the explicit public-call adapter. Backend, recovery provenance and actual caller composition remain separate duties. [SIGNING_ORDER.md](SIGNING_ORDER.md) |
| Public-call source audit | **24 public Engine entrypoints** inventoried; ordinary terminal-error, monotone-round, synchronous retirement-fence and prior-PV-before-PC paths reviewed. Textual drift checks pass, but this is not a mechanized control-flow proof. [PUBLIC_API_AUDIT.md](PUBLIC_API_AUDIT.md) |
| Integrated Quint suites | **Latest follow-up: 39 distinct files typecheck; 261 deterministic case executions PASS across 51 completed suites**, including reachable decisions and deliberately broken abstract-rule/monitor controls. Encoding/generator self-tests also pass separately. Case executions across configurations/imported modules are not 261 unique test definitions and are not exhaustive model checking. Current evidence: `results/followup-quint-integration.log`, with aggregation and input checks in `results/followup-final-integration.log`. The historical 28-file/195-case and earlier 101-case logs remain unchanged. |
| Independent proof review | Fresh Lean trust-0 builds and standard-axiom audits pass, including eight additional durable-history/publication witnesses and corollaries; no critical theorem hole found. All 42 signing-order assertion sites (66 harness instances) succeed. A further independent read-only Kani/RX scope review found no consequential overclaim or vacuity defect; it preserves the stub/structural boundaries and qualifies a minor check-count ordering ambiguity (`results/slice-proof-independent-review.log`). The concrete refinement obligation remains explicit. [PROOF_REVIEW.md](PROOF_REVIEW.md), [BOUNDARY_REVIEW.md](BOUNDARY_REVIEW.md), [DURABLE_REVIEW.md](DURABLE_REVIEW.md) |
| Lean/Rust integration reruns | **Latest follow-up: 20 Lean modules PASS** with only the standard printed axiom closure; **389 Rust tests PASS, zero failures**, across 20 library/integration/doc-test targets in a single fresh serial invocation. Eight existing ignored tests and the one excluded nonterminating legacy demo remain explicit. `results/followup-lean-parent.log`, `results/followup-tenderlink-serial-parent.log`, `results/followup-final-integration.log`. The first parallel Rust invocation failed on a socket bind; that failure and the focused successful retry are retained separately in `results/followup-tenderlink-{parent,port-retry,recovery}.log`, not combined into the pass count. Historical 19-module and Rust integration logs remain unchanged. |

Integration reruns are retained as `results/*integration*.log`. The final complete
finite-graph rerun independently reproduced **4,132 + 439,704 agreement states** and
**3,622,266 one-nonnil-value durability states**, with all queues empty; the scoped
weighted-arithmetic check passed too (`results/finite-final-integration.log`). These
are reruns of the original domains, not additional unique states or a two-value
exhaustive durability result. TLC's fingerprint qualifications remain in the raw
log. The owned checker processes were stopped and their port released.

Completed, failed, timed-out, and historical runs are distinguished in the
individual reports. The earlier results below remain evidence at their stated
bounds; they are not silently upgraded into proofs of the full implementation.

## Initial verification results — 2026-11-29

| Check | Result and exact scope |
|---|---|
| Full safety induction | **PASS** for `kernel` (weights `[3,3,1,1]`, two faulty weight-1 keys, two rounds), `uniformKernel` (four equal weights, one faulty key, two rounds), and `justifiedKernel` (equal weights, **three rounds**). Two nonnil IDs plus nil. Base and preservation hold; the three-round run also explicitly checks implication of agreement. |
| Complete agreement-kernel state graphs | **PASS**, 4,132 weighted states and 439,704 equal-weight states; rounds `{0,1}`, two nonnil IDs plus nil. Both queues emptied. |
| Complete durable-authority state graph | **PASS**, 3,622,266 states; one signer, two heights, two rounds, two vote kinds, **nil plus one nonnil value**. Queue emptied. |
| Weighted arithmetic | **PASS**, WA1–WA5 for all four-member weights in `1..3`, faulty subsets, and signer-set pairs under the strict fault premise. SMT initial-state checking, not sampling. |
| Typechecking and deterministic tests | **PASS**, six model/test files and **42 tests**, including intentional toy-rule failures, reachable decisions, Byzantine-proposer views and disabled-frame regression. |
| Detailed retained-evidence sampling | **PASS**, **6,000 traces**, each up to 150 transitions, using `fullStep`: `equal4` 1,000 (seed 2801), `weighted4` 1,000 (2802), `boundary4` 3,000 (2803), `heavy4` 500 (2804), `alone` 500 (2805). All five configurations rerun after the sampler guard fix. This is sampling, not exhaustive verification. |
| Rust default-feature regression suite | **PASS**, 389 tests; 8 existing ignored tests remain ignored, and the pre-existing nonterminating `tests::single_rt` demo is explicitly excluded. No production source or test modifications. |

Raw output is retained in [`results/`](results/): induction obligations, graph
counters, and test names. From this directory, `sha256sum -c
results/EXTENDED_SHA256SUMS` checks the integrated current sources and rerun logs.
The follow-up integrity manifest includes changed host sources and new regression
logs; it is not a claim that historical proofs ran on those changed host bytes.
The pre-fix host source manifests and audits remain unchanged and refer to the
production files at `0ddcf67ab` (the original `e1ccfcd53` production baseline).
Their hashes must be checked against that checkout, not the remediated host files.
The original `results/SHA256SUMS` remains a historical pin for commit `8e27c651f`:
`durability.qnt` now has additional induction predicates/tests, and `package.json`
has expanded commands. The original durability initializer, actions and safety
predicate (lines 1–177) remain byte-identical; old results retain their old scope.
Two later package manifests also intentionally pin historical report text:
`retention-sha256.txt` pins `RETENTION.md` at `92e573491`, and
`durability2-pins.sha256` pins `DURABILITY.md` at `2cb741a73`. Their current
non-report entries and those historical report hashes were independently checked
in `results/historical-pins-integration.log`; raw manifests were not rewritten.
The original `storage-layout-SHA256SUMS` pins its historical driver, template and
report at `7864220dc`; the stronger follow-up has a separate
`results/followup-storage-final/SHA256SUMS` with repository-root paths. Historical
storage inputs/logs remain byte-identical, rather than being overwritten by the
new arbitrary-limits proof.
`adversary-pins.sha256` additionally names a worktree-local Lean executable and was
checked from that toolchain's original checkout, recorded in
`results/adversary-manifest-integration.log`. Initial direct manifest-check failures
are retained rather than hidden. The final reconciliation verified **28 scoped
manifests / 476 entries**, distinguishing the historical bytes and original tool
path (`results/manifests-final-integration.log`). The current integrated manifest
is the one to check in this checkout.
The tools used were Quint **0.35.0**, Apalache **0.62.4** (including TLC), Rust
evaluator **0.8.0**, Node **25.8.1**, and OpenJDK **25.0.2**. TLC uses state
fingerprints; its reported collision estimates are in the logs. Tool correctness
and the handwritten abstraction remain part of the trusted verification boundary.

## The network assumption: no delivery guarantee

For safety, a message may be lost forever, delayed arbitrarily, duplicated,
reordered, replayed, or selectively delivered. A faulty participant may send
conflicting messages to different peers. There is no FIFO, common-view,
reliable-broadcast, eventual-delivery, fairness, clock-rate, or STP-ACK axiom.
Not receiving evidence can prevent a decision; it cannot license a vote.

Authentication is **not** supplied by an assertion that STP is reliable. At the
consensus boundary, a correct identity's signed record must actually have been
produced by that identity. Byzantine identities may produce arbitrary records.
The models' append-only `signed`, `pv`, `pc`, and `headers` sets are *ghost
history*: a hostile environment may retain and replay old signatures. They are
not extra storage granted to the bounded implementation.

Progress is a separate question. “Messages will probably arrive” is not a
sufficient deterministic termination assumption: useful proposal messages can
keep disappearing while unrelated messages arrive. No liveness theorem or
probabilistic delivery claim is made by these checks.

## Assumptions versus implementation duties

The categorized contract is in [ASSUMPTIONS.md](ASSUMPTIONS.md). In brief:

- Agreement uses **honest quorum intersection**, one authenticated interpretation
  of the height, and authentic semantically bound evidence. The conventional
  strictly-below-one-third faulty-stake contract is sufficient, not the smallest
  arithmetic condition for safety under a strict quorum. Historical evidence
  requires a lifetime/cumulative key-history bound, not just a snapshot fault bound.
- Crash-safe implementation additionally needs atomic, persistent, nonrollbackable
  authority and one effective owner of each overlapping physical key/signing scope.
- External validity additionally needs sound validation of the exact body against
  the authorized parent; the agreement theorem alone does not establish validity.
- Write-before-sign, legal lock transitions, valid-only signing, publication fences,
  correct context reconstruction and fail-closed integer exhaustion are **duties to
  prove about the implementation**, not outcomes to disguise as external axioms.

These requirements are independent of transport reliability. Removing them changes
the theorem, not merely the test setup.

## Models and what they establish

| File | Scope | Deliberate boundary |
|---|---|---|
| `kernel.qnt` | Strict weighted quorums, actual signature provenance, signing once, arbitrary increasing rounds, nil, locking, older-polka justification, any-round decision-certificate agreement | Evidence can be used immediately once signed; no storage, proposers, or transport mechanics. This permissive abstraction includes more voting schedules than D28. |
| `d28.qnt` | One current PV/PC column per signer, protected own columns, per-frame supported replacement, greatest-cut jump before merge, no future-vote accumulation, proposal slot/exact header identity, form A versus B, late VC, pending/old-round DEC, validity and completed-transition recovery | VC is metadata, not a physical allocator; groups are flattened. The original oracle requires both Valid and Invalid judgments to be correct and omits some same-ID validity propagation; historical results retain these restrictions. |
| `permissive_validity*.qnt` | Additive false-negative and fresh-copy validity actions, unchanged safety/correspondence checks, reachable decision witnesses and seeded continuations | Corrected coverage for selected omissions, not exhaustive or inductive verification; physical aliasing, VC identity and tagged storage remain abstract. |
| `durability.qnt`, `durability2*.qnt` | Separate volatile/durable images, intent/checkpoint/sign/publish cuts, crash, round/height retirement, precommit lock publication; two-value induction and separately fenced irreversible authority | Atomic image replacement is assumed, not proved. One generic vote kind plus PC; no proposal-body staging or quorum proof. |
| `composition.qnt`, `correspondence.qnt` | Finite context-adoption skeleton and an unfiltered transition monitor on the detailed protocol model | The composition skeleton does not replace multi-round locking; monitor results are tests/sampling, not a complete refinement proof. |
| `retention*.qnt` | Pool/reference and callback-lifetime lemmas plus combined retained-state model | Modular inductions are distinct from the combined model's sampling; neither proves physical storage or the whole allocator. |
| `weighted_arithmetic.qnt` | Universal integer-mass quorum arithmetic, including strict versus non-strict fault boundaries | Mathematical sums, not Rust machine accumulators. |
| `unbounded*.lean`, `composition_unbounded*.lean` | General weighted agreement, authorization/signature separation, node-local barriers, and authenticated cross-height composition | Explicit protocol/host interface; actual Rust-to-legal-continuation bridge remains open. |
| `adversary_refinement.lean` | Exact completion simulation for arbitrary outsider changes, cross-time certificates and cumulative excluded-key classification | Real key-history classification, cumulative fault bounds and Rust event correspondence remain premises. |
| `durability_unbounded.lean`, `retention_unbounded*.lean`, `validity_unbounded.lean` | General-domain signing-image, retained-reference, callback and external-validity theorems | Separate abstractions with their own premises, not automatically one combined whole-node theorem. |
| `quorums.qnt` | WA1–WA5 arithmetic for every four-member weight assignment in `1..3`, every faulty set, and every pair of signer sets satisfying the fault premise | Finite arithmetic check; the general algebra below is not inferred from finite enumeration. |
| `d28_tests.qnt`, `boundary_tests.qnt` | Reachable decisions, old DEC after crash/advance, retained pending validation, late VC without relock, exact form-A authorization, form-B handling, packet jumps, duplicates, nil, Byzantine proposer/invalid body, opaque signature identities | Deterministic tests show behaviors are reachable and specific rules distinguish inputs; they are not proofs over all schedules. |

`d28.qnt` encodes absent row as `-1`, nil as `0`, valid body IDs as `1,2`, and
invalid body ID as `3` in the four-member configurations. They are never interchangeable.
A header has `(round, value, validRound, salt)`: `salt` distinguishes two valid
signature-byte identities with identical semantic content. Correct proposers
publish once; Byzantine proposers can supply both identities and arbitrary
values/older-round claims.

The detailed `fullStep` combines useful structured deliveries with arbitrary
sequences of up to `N+1` already signed records, including repetition, conflicting
Byzantine records, mixed rounds/kinds, and an optional header. This generator is
limited explicitly to `N <= 4`; it is not a claim about arbitrary roster sizes.
Some flattened combinations are more permissive than an actual wire frame.
No random run, however large, exhausts that transition relation.

Local state retains only the current rows and a bounded ENTRY, SLOT, VC and
PEND representation. Ghost history grows with the verification domain. This
structural model is **not** a byte/RSS bound or a proof of the three-body/four-
region allocator. Pre-round startup, full tagged-callback generation handling,
observers, configuration transitions, and machine-integer overflow are not
fully modeled in `d28.qnt`; corresponding Rust tests are supporting evidence,
not a refinement certificate.

### Assertions, not assumed outcomes

The kernel checks same-round polka uniqueness, all-round decision-certificate
agreement, and the decision lock barrier. None appears in its action guards.
`fullInductive` strengthens them with latest-lock and causal conflicting-vote
history. Apalache checks initialization and preservation; with `--invariant
agreement` it additionally checks that the inductive predicate implies agreement.
A depth-one **induction obligation** is not a depth-one execution search.

The detailed model checks authenticated rows, correct signing once, lock/VC
provenance, exact pending certificates, justified-header provenance, current
own-vote consistency, distinct/typed ENTRY evidence, decision agreement, validity,
and certificate/polka uniqueness. A faulty model that never decides would pass
agreement vacuously, so the test suite explicitly reaches decisions for either
value, after round changes, through delayed DEC, and with a Byzantine proposer.

### Why the agreement argument does not need timely messages

Let total weight be `W`, faulty weight `B < W/3`, and quorums have weight
strictly greater than `2W/3`.

* Two quorums overlap in weight greater than `W/3`, hence in a correct signer.
  A correct signer votes once per kind/round, so two distinct values cannot
  both have prevote quorums in one round.
* A precommit quorum for value `v` at round `r` has a correct cohort `L` of
  weight greater than `W/3`. Each signed after establishing a lock on `v`
  supported by an actual prevote quorum at `r`.
* Suppose a conflicting later prevote quorum exists. Choose its **least
  certificate round** `s`, not the earliest time someone receives it. That
  quorum intersects `L`. The intersecting correct signer could vote differently
  only with an intervening conflicting older polka, or after relocking on a
  polka. Either gives a conflicting polka in `[r,s)`, contradicting same-round
  uniqueness or minimality. Nil votes, pruning and monotone round jumps do not
  erase the lock.
* A conflicting decision quorum requires such a conflicting polka; therefore
  all decision certificates agree, including old certificates delivered late.

This is the general conditional mathematical argument, following D28's source
proof. Its unbounded quantifiers are **not** certified by the finite instances;
the separate checked Lean construction in [UNBOUNDED.md](UNBOUNDED.md) establishes
that general abstract result.

## Correspondence to the Rust implementation

Paths below are relative to `tenderlink/`; line references use baseline `e1ccfcd53`.

| Obligation / action | Source |
|---|---|
| Positive weights, distinct keys, checked total; strict quorum/witness | `src/d28.rs:116–145,223–227` |
| Group signature, height, kind and distinctness checks | `src/d28/core.rs:9–47,74–106` |
| Per-tuple support, deduplicated across a frame | `src/d28/core.rs:74–139` |
| Jump before merge; protected own signing column | `src/d28/core.rs:277–307` |
| Greatest weighted cut, self exclusion, single-frame witness | `src/d28/core.rs:405–453` |
| Exact-header slot replacement and form-A justification | `src/d28/core.rs:308–363` |
| Prevote lock/justification predicate | `src/d28/core.rs:639–670` |
| Polka, lock and nonnil PC; late VC without second PC | `src/d28/core.rs:672–714` |
| Nil PC and evidence-backed next round | `src/d28/core.rs:717–744` |
| Any-round DEC, pending pin, valid-only decision | `src/d28/core.rs:249–267,479–515,585–615` |
| Tagged validity resolution | `src/d28/core.rs:524–551` |
| Preserve lock/VC/PEND on ordinary round entry | `src/d28.rs:1409–1455` |
| Intent/checkpoint before signer invocation | `src/d28.rs:1173–1241,1533–1598` |
| Reconcile and reinsert durable choices before ordinary guards | `src/d28/core.rs:920–1065`, `src/d28/recovery.rs` |

This is a reviewed, handwritten mapping, not mechanically checked refinement.
The original design/proof lives in the separate supplied
`tendermint_reduced_proof/designs/D28-weightedpacketjump/` checkout; the tests and
models here do not depend on that path being installed.

## Host/chain composition remains conditional

Fixed-height agreement does not establish that all nodes use the same roster
or validate against the same parent. `D28-PROOF.md:21–63` spells out that
composition contract. In chain-compatible mode PV/PC signing preserves the
existing namespace/key/value/height/round contract and does **not** add D28's
entire configuration hash. The host must uniquely authorize each height's roster.

The runtime checks same-height configuration consistency
(`src/d28/runtime.rs:1749–1772`). The host selects strict versus legacy
certificate rules by upgrade height in `strict_quorum_at`
(`zebra-state/src/new_network/bft.rs:860–865` in `zebra-crosslink/`), whereas the
D28 core always uses strict weighted quorum. This package does not establish
that every sync/admission/legacy-upgrade path satisfies the same authorized
configuration, threshold and parent-validity contract. Nor does it defend
against later compromise of retired keys. These are explicit deployment proof
obligations, not a newly demonstrated implementation exploit.

## Run locally

Requirements: Node >=18, Python 3 for the elaboration self-tests, Java >=21 for
the pinned Apalache release, and network access for the first pinned tool download. No testnet or deployed peers/devices
are contacted. Some Rust regression tests use localhost STP; this is not an STP
proof. Quint's evaluator and Apalache are cached under the user's tool cache.
No global npm installation or system JVM change is necessary.

```sh
cd tenderlink/formal
npm ci --ignore-scripts --no-audit --no-fund
# On the verification host only (default java was 17; Java 25 is installed):
export JAVA_HOME=/usr/lib/jvm/java-25-openjdk
export PATH="$JAVA_HOME/bin:$PATH"
export TMPDIR=/var/tmp  # /tmp was full on this host

npm test                    # typechecking + positive/negative-control tests
npm run test:continuations  # original 400 prefix continuations, NOT proof
# Additional 2,000 prefix continuations (100 transitions after each real decision):
./node_modules/.bin/quint test permissive_validity_continuations.qnt --main permissiveContinuationsEqual --match 'certifiedRandomContinuationTest$' --max-samples 1000 --seed 292911 --verbosity 1
./node_modules/.bin/quint test permissive_validity_continuations.qnt --main permissiveContinuationsWeighted --match 'certifiedRandomContinuationTest$' --max-samples 1000 --seed 292912 --verbosity 1
npm run verify:finite       # complete finite graphs + weighted arithmetic
npm run verify:inductive    # three-round base/preservation/implication obligations
npm run simulate            # seeded retained-evidence sampling, NOT proof
```

The finite graph checks use `tlc.json` (two workers, 3 GiB heap). They check all
reachable states in their finite domains, not a depth-limited prefix. Apalache
induction still has **finite round/value/roster domains** despite proving all
execution lengths within them. Tool failure, timeout, or an unfinished graph is
never a pass. The historical two-nonnil-value durability **state graph** was not
completed; only the nil/one-nonnil graph is reported exhaustive. The extended
investigation independently completed **induction with two competing nonnil
values** at two heights/two rounds. The larger three-height/three-round induction
attempt timed out. These are different result classes; see
[DURABILITY.md](DURABILITY.md).

Negative controls deliberately weaken **toy model** rules: forget the lock,
sign before persistence, restore an old signing image, or split lock publication
from a precommit intent. They must expose a violation. Threshold tests separately
check strict-boundary conformance; merely replacing `>` with `>=` is not claimed
to break agreement under every strict fault bound.

Selected implementation regression checks (91 tests, all passed in this work):

```sh
cargo test --offline --locked --manifest-path tenderlink/Cargo.toml \
  --lib d28::tests:: -- --test-threads=2
cargo test --offline --locked --manifest-path tenderlink/Cargo.toml \
  --test d28_public --test d28_durable --test d28_chain --test d28_wire \
  -- --test-threads=2
```

Run those two commands from the repository root. They include signature/group
validation, all tested crash cuts, exact-header aliasing, stale validity tags,
strict weight boundaries, finite-integer exhaustion, malformed wire data, and
loss/reordering in an in-memory network. They do not prove STP or production
image-file/device durability. The whole Zebra node suite was not run.

A broader default-suite attempt completed 229 library tests (two ignored) but
could not terminate: the pre-existing `tests::single_rt` at `src/lib.rs:6671`
calls `run_instances(usize::MAX)`, which awaits `std::future::pending()` at
`:4955`. That run was cancelled, not counted as a suite pass, and is preserved
in `results/rust-suite-incomplete.log`. No Rust test/source change was made.
The bounded rerun **completed successfully: 389 passed, 0 failed, 8 existing
ignored tests, and that one explicitly filtered demo**, across the default-
feature library, integration and doc-test targets. Bench-feature-only tests
were not enabled. The exact rerun command, from repository root, is:

```sh
cargo test --offline --locked --manifest-path tenderlink/Cargo.toml \
  -- --test-threads=2 --skip tests::single_rt
```

Its complete output is `results/rust-suite.log`. An intervening cancelled
retry is also retained as `results/rust-suite-cancelled.log`; it is not counted
as a pass. The cancellation exposed a harness subprocess-cleanup defect, not a
D28 failure; its orphan was stopped and the defect reported separately.

The first detailed-model sampling batch completed the 1,000 equal-weight,
1,000 unequal-weight and 3,000 boundary-weight traces, then was stopped while
the single-correct-node instance spent minutes enumerating disabled inputs.
`arbitraryFrame` now selects only recipients satisfying `receive`'s existing
`phase != decided` guard **before** choosing a packet. This removes no enabled
transition. The 50-trace diagnostic and a regression reaching all decisions then
checking that frame reception is disabled both pass. The interrupted output is
preserved as `results/simulation-aborted.log`; unfinished sampling is not a pass.
