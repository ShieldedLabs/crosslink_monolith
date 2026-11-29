# Combined retention follow-up (2026-11-29)

**Combined induction remains UNPROVED.** This report records additive formal
artifacts on baseline `7864220dc101683fea8203b50399764fe64e9058`. Historical
models, evidence and manifests are not rewritten. No Rust or deployed system
is changed.

## Completed obligations and honest result accounting

* The **historical small instance's projection to the frozen original safety**
  now passes: `retention_combined_monitor_small`, `monitorInit`,
  `monitorStutter`, `projectionAtom`, depth zero, 207.105 seconds reported,
  exit 0. This uses the existing complete arbitrary initializer, not real init
  or a chosen set of examples. See `results/followup-retention-20261129/small-projection.log`.
* **Direct full real base PASS**, `monitorRealInit`, unmasked `proofAtom`,
  depth zero, 54.912s reported, exit0; raw VCGen1, State0 holds and terminal
  `NoError` (`direct-full-base/{client,server}.log`).
* **Direct small real base PASS**, same unmasked obligation, 63.495s reported,
  exit0; raw VCGen1, State0 holds and terminal `NoError`
  (`direct-small-base/{client,server}.log`).
* **Direct full projection PASS**, complete arbitrary `monitorInit`, unmasked
  `projectionAtom`, stutter/depth zero, 597.453s reported, exit0. Raw VCGen1,
  State0 invariant0 holds and terminal `NoError` are retained in
  `direct-full-projection/{client,server}.log`. The full admitted 576-tag history
  powerset and both independent complete images are retained. Peak sampled owned
  RSS was 2,808,096 KiB; all recorded client/server PIDs were subsequently absent.
* **Direct full callback-part preservation PASS**, 261.861s reported, exit0:
  complete arbitrary `monitorInit`, unchanged `monitorStep`, phase-masked
  `monitoredCallbackAtom`, depth1. Raw VCGen1, one initializer, all19 transitions,
  **all19 State1 invariant checks hold** (server lines68–104), then terminal
  `NoError` (line106). This proves only `I(s) and T(s,s') implies callbackOK(s')`.
  It does not prove preservation of the remaining candidate clauses. The
  phase-masked State0 check is not counted as preservation evidence. Both owned
  groups were cleaned and leaders reaped (`direct-full-callback-part/`).
* **Direct full output-part preservation TIMEOUT / PARTIAL**, 300s client
  budget, 19:13:48–19:18:53Z. Raw VCGen1, one initializer and all19 transitions
  were accepted; ten State1 invariant checks held and the eleventh was unfinished.
  There is no terminal `NoError` and no completed output-component theorem.
  Cleanup reaped both leaders and left no live group members
  (`direct-full-output-part/`). The batch shell alone was paused between the
  completed callback query and this query for a coordinator's memory-lock hold;
  no active query or proof predicate was paused/changed. No timing claim is made.
* **Direct small all-action closure TIMEOUT / PARTIAL**, 900s client budget,
  18:35:19–18:50:24Z, not a completed proof. One arbitrary initializer, all19
  transition alternatives and one VC were accepted. The phase-masked State0
  and four successive State1 checks held; a fifth State1 query was unfinished.
  No terminal `NoError` was emitted. Peak sampled owned RSS was 2,117,352 KiB
  across450 samples. Both recorded PIDs were absent and port8942 was free after
  cleanup. This is four partial preservation checks, not closure of19 actions
  (`direct-small-closure/`).

A timeout, resource stop, interrupted query or unchecked obligation is not a
pass. Full candidate preservation remains open: finite shape, reference coherence,
tag-image consistency, output/image/intent coherence, and working/durable order
have no complete conjunct-preservation receipt. Completing callback preservation
alone does not establish induction or reachable-state callback safety.

The small instance has height `{0}`, rounds `0..1`, generations `1..3`, ghost
birth clock `0..3`, all three body positions, all four certificate regions,
all three active roles, valid IDs `1,2`, invalid ID `3`, both header salts,
and all 108 possible admitted tags. Its height bound disables `nextHeight`;
no height-reset theorem follows. The full instance retains the original
height/round `0..1`, generation `1..4`, clock `0..6`, and all 576 tags.

## Exact alternative encoding

`retention_combined_direct_prepare.py` generates
`retention_combined_direct_{full,small}.qnt` from the historical scalar-column
models. It changes the proof-only generator and representation of finite
membership predicates, not the imported operational transition relation.

1. Each finite map-column choice is replaced by one independent scalar choice
   per exact map key. The reconstructed body, certificate, reference, intent
   and scalar fields are the same records. All physical positions, including
   unreferenced positions and absent-reference payloads, remain independent.
2. Tag/output membership is factored into its exact field constraints. For a
   Tag, height lies in the instance's height set, header height equals tag
   height, round/value/salt and generation/birth lie in their original factor
   sets. Choosing these projections in the original Cartesian construction
   produces precisely that record. This is an equivalence, not an approximation.
3. The generator filters by `semanticInvAt`: exactly the original candidate's
   non-typing clauses. Its choices already guarantee every omitted typing,
   finite-domain, keyset and clock clause. The **checked candidate still contains
   all those clauses**. Removing redundant construction assumptions does not
   remove any invariant starting state or guard the step with a desired result.

For the inverse construction, take any state satisfying `proof`. Choose each
independent scalar to be the corresponding field of that state, its exact
`tags` and `outputs` subsets, its clock and callback Boolean. Typing supplies
membership in each choice domain. Reconstructing all records returns the same
state, and its remaining semantic clauses satisfy the filter. Thus the direct
initializer covers every state of the stated invariant; no reachable-state
sampling is substituted for arbitrary-state induction. Completeness of this
handwritten/generative construction and correctness of Quint/Apalache remain
trusted proof-construction boundaries.

The proof phase is unchanged: `monitorInit` sets `didStep=false`; every original
step is conjoined only with `didStep'=true`; the checked predicate is
`not(didStep) or proof`. At depth one it is exactly the post-state candidate.
Base checks must use **unmasked** `proofAtom` with real init. Projection checks
use `projectionAtom`, never the phase-masked predicate as their premise.

`retention_combined_direct_split.qnt` additionally names the 19 unchanged action
alternatives separately, with exactly their original finite nondeterministic
arguments and only the same phase assignment. Removing unused choices from an
individual alternative is exact because each removed choice domain is nonempty.
Action-specific successes, if any, must not be called all-action preservation.

`retention_combined_direct_conjunct.qnt` partitions the **full** candidate into
six parts: finite shape/domain typing; reference/certificate/lock coherence;
tag watermarks/acquisition identity in both images; the callback Boolean monitor;
valid/non-equivocating local outputs plus their links to both images and intent
bounds; and working/durable height/round order. A normalized source-conjunct
comparison verifies that these parts contain exactly the candidate's 15 outer
clauses, after expanding `weakInvAt` and the original two output aliases. No
clause is dropped or duplicated. Each preservation query starts from the
**complete** arbitrary invariant generator and uses the **unchanged** original
`step`, not a part-specific initializer or desired post-state guard.

Writing `I = P1 and ... and P6`, a part check establishes only
`I(s) and T(s,s') implies Pi(s')`. Only completed checks of **all six** parts,
plus real base and projection, would establish the requested induction. A
completed subset is useful conditional one-step preservation, not an induction
certificate or a proof that all reachable states satisfy `I`. The callback/output
part wrappers use the same phase optimization: complete `monitorInit` sets the
phase false, and **every** original step is conjoined unconditionally with
`didStep'=true`. The masked predicate is exactly the selected part at State1.
A masked State0 success is not evidence of part preservation. The final wrapper
passes exact decomposition/phase fixtures, including a deliberately bad
`callbackOK=false` initializer outside the candidate whose successor is rejected
by the phase1 callback predicate (`conjunct-phase-final-tests.log`).

## Tests and encoding controls

Scoped checks pass **seven typechecks and 31 Quint tests** using the
**TypeScript evaluator**: the six-file/28-test suite in
`results/followup-retention-20261129/final-scoped-tests.log`, plus the final
conjunct wrapper typecheck and three decomposition/phase tests in
`conjunct-phase-final-tests.log`. The former includes six positive traces and
two abstract incomplete-candidate controls per instance, five full/four encoding
controls, and three split-monitor phase controls.

Seven Python generator checks pass in `generator-phase-exact-final-tests.log`:
regeneration and all 190 independent scalar domains/reconstruction uses;
normalized `wf` correspondence to frozen `wellFormed`; full candidate-source
comparison except factored tag/output membership; exact semantic-filter conjunct
equality after deleting only construction-guaranteed typing/domain clauses;
fail-closed hash mutation/unknown-instance controls; the exact 15-clause
six-part decomposition comparison; and source-exact monitor action/predicate
identities that exclude any additional step guard or conditional phase update.
The transform pins both
historical inputs and the frozen operational source, checks exact replacement
and module/generator delimiter counts, and rejects unexpected column/choice
counts (40 columns, 44 original choices, 190 expanded scalar fields).
The Rust evaluator rejects its deeply nested serialized nondeterministic choices
with `recursion limit exceeded`; that failed attempt is retained and is not a
model counterexample or successful test. This tool limitation changes neither
the requested SMT formulas nor the ordinary operational actions.

The factorization tests compare the actual Quint predicates with actual
Cartesian-domain membership over extended finite universes, including out-of-range
fields; they also assert 576/108 tag and 24/12 output domain cardinalities.
These are encoding tests, not preservation certificates. The unused-payload
control deliberately admits unrelated garbage in every unreferenced physical
position and noncanonical payloads in absent references, with independent work
and durable images. Positive traces still include three distinct retained bodies,
stale exact-header callback rejection, an old-round pending decision after crash,
PC publication followed by a competing SLOT, and a recovered proposal intent.

## Scope and assumptions

Both representations retain the frozen model's **two-sided validity oracle**:
Unknown is permitted for any value, Valid only for IDs `1,2`, and Invalid only
for non-valid IDs. Neither establishes the merely sound-Valid/false-negative
case. Callback identity, reference/certificate/lock coherence, validity of local
semantic outputs and local non-equivocation are the target safety properties;
there is no cross-node agreement claim.

The assumptions in `RETENTION.md`, `RETENTION_COMBINED.md` and
`RETENTION_MONITOR.md` remain: exact symbolic identities, externally verified
certificate admission, trusted higher-height transition, successful ordinary
storage operations, publication fencing, nonwrapping bounded generations, and
recovery of the latest whole acknowledged committed image. No physical-backend,
error/poison path, signature microstep, machine-u64, Rust refinement, unbounded
combined model, quorum, liveness or networking result is added.

## Resources and reproduction

Run from the worktree root. No installation is required. The bounded runner
`retention_combined_followup_run.py LABEL [options]` owns a new server and client,
checks dedicated port8942 is unused, takes the shared admission lock before
server launch, sets `TMPDIR=/var/tmp`,
`JVM_ARGS='-Xmx3g -XX:ActiveProcessorCount=2'`, and stops only its own process
groups after completion/timeout. It records exact commands, source/tool hashes,
UTC times, outcome and sampled owned-process-group RSS; it stops the checker if
total sampled owned RSS exceeds 8 GiB. A 3 GiB Java heap is not a total-RSS cap.
Fresh result directories are required so historical evidence is never replaced.
Prior runner revisions are retained byte-for-byte as `runner-initial.py` and
`runner-hardened-v1.py`, matching their in-flight run hashes. Subsequent runs use
hardened owned-group cleanup: descendants are checked even when their launcher
has exited, TERM has a 10-second grace then KILL has a 5-second bound, and the
duplicated shared-lock descriptor is held through both client/server cleanups.
The final runner additionally bounded-waits its own leader for reaping and
converts SIGTERM into an interrupted outcome with the same `finally` cleanup.
Five private neutral fixture tests pass (`runner-tests-signal-final.log`),
including a descendant outliving a successful launcher, TERM-resistant cleanup,
duplicate-lock retention/release, and actual SIGTERM interruption of a private
neutral server/client pair. That fixture uses an ephemeral port, private lock
and neutral local executable scripts, never a real verifier or shared lock.
Zombies are excluded from live-group counts rather than pretending they can be
killed again. Early hardened receipts may have `server_exit=null` due a reaping
race while reporting no live group members; the final runner waits explicitly
and treats an unreaped leader as cleanup failure. These are runner checks, not
model proof obligations. Metadata's client-zero `PASS` label is not
alone a certificate: raw VCGen, invariant checks and terminal `NoError` must
independently support each result counted above. The final independent cleanup
audit (`final-cleanup-audit.json`, 19:19:53Z) finds every recorded owned
server/client PID and batch shell absent, no live owned process-group members,
and no listener on dedicated port8942. Maximum sampled owned RSS across all
sampled runs was 2,808,096 KiB; the first historical-small projection was not
RSS-sampled. The output-part timeout peaked at 2,177,364 KiB over151 samples.

The first historical-small projection used the same capped environment and
port8942 with a 590-second client budget and an explicitly owned server, before
the reusable runner was introduced. Its server log and diagnostics are retained.
Its exact command/environment/tool/source hashes are retained in
`historical-small-projection-command.json`; total owned RSS was not sampled for
that first run. Subsequent runs use the reusable runner and retain RSS samples.

The complete final rerun (`final-validation-complete.log`) passes all seven
file typechecks, all31 Quint fixtures, seven generator tests and five cleanup tests.
The scoped deterministic/encoding suite can be reproduced with:

```sh
Q=tenderlink/formal/node_modules/.bin/quint
python3 -O tenderlink/formal/retention_combined_direct_prepare.py --check
PYTHONDONTWRITEBYTECODE=1 python3 tenderlink/formal/retention_combined_direct_prepare_test.py
PYTHONDONTWRITEBYTECODE=1 python3 tenderlink/formal/retention_combined_followup_run_test.py
for kind in full small; do
  for main in retention_combined_direct_${kind}_tests retention_combined_direct_${kind}_candidate_controls; do
    "$Q" test tenderlink/formal/retention_combined_direct_${kind}_tests.qnt \
      --main "$main" --backend typescript --max-samples 1 --seed 1 --verbosity 2
  done
  "$Q" test tenderlink/formal/retention_combined_direct_encoding_tests.qnt \
    --main retention_combined_direct_${kind}_encoding_tests \
    --backend typescript --max-samples 1 --seed 1 --verbosity 2
done
"$Q" test tenderlink/formal/retention_combined_direct_split.qnt \
  --main retention_combined_direct_split_small \
  --backend typescript --max-samples 1 --seed 1 --verbosity 2
"$Q" test tenderlink/formal/retention_combined_direct_conjunct.qnt \
  --main retention_combined_direct_conjunct_full \
  --backend typescript --max-samples 1 --seed 1 --verbosity 2
```

For example, reproduce the full-instance completed projection with a fresh label:

```sh
python3 tenderlink/formal/retention_combined_followup_run.py fresh-full-projection \
  --model retention_combined_direct_full.qnt \
  --main retention_combined_direct_full_monitor --init monitorInit \
  --step monitorStutter --invariant projectionAtom --max-steps 0 --seconds 900
```

All verifier calls are individually bounded and sequential. Fresh `LABEL`
arguments are required on reproduction to preserve retained evidence. Exact
commands and tool/source hashes for each original query are in its command and
result JSON receipts; final source/artifact hashes are in `SHA256SUMS`.
