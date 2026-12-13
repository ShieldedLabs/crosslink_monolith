# Combined retention finite-induction follow-up

**Combined finite induction remains UNPROVED.** Explicit finite leaf generators
resolve the original unassigned-Image encoding error, and both full-domain
representations pass real initialization. Full preservation did not complete:
two 590-second timeouts and a later scalar-column run interrupted by the harness
hard deadline produced no `State 0` invariant outcome. No implication-to-safety
check completed. Deterministic witnesses and incomplete-candidate controls pass;
none of these partial results is a completed induction certificate.

This formal-only follow-up imports the original `retention.qnt` with its complete
published finite bounds (height/round `0..1`, generation allocations `1..4`, ghost
birth clock `0..6`, three body slots, four certificate regions, three active roles,
body IDs `1,2,3` with `1,2` valid, and both exact-header salts). No operational
action in the imported model is modified. This is not a Rust refinement proof,
unbounded combined-model proof, quorum/admission proof, or deployed-system test.

The frozen imported model has a **strong two-sided validity oracle**:
`retention.qnt:60–61` permits Unknown for any value, Valid only for IDs `1,2`, and
Invalid only for ID `3` (or other non-valid symbolic IDs in unconstrained payloads).
In particular it does not model a false Invalid answer for a semantically valid
body. This is stronger than the usual one-sided sound-Valid premise. Any result
here applies to that exact oracle scope; it does not establish safety/refinement
under arbitrary false-negative host validation. The production code is unchanged.

## Result accounting

| Check | Observed result |
|---|---|
| Final actual `init => proof` | **PASS**, one SMT VC, 40.573s reported; original real initializer, final explicit-parameter main, effective 3 GiB/two-worker cap. `retention-combined-base-final.log`. |
| Model/test typechecking | **PASS**, all three scoped model/test pairs parse/typecheck during their successful typecheck/test commands. |
| Final witnesses/controls | **PASS**, six positive traces and two arbitrary-state candidate controls; both bad starting states are excluded by the strengthened candidate. |
| Initial broad arbitrary-state attempt | **TIMEOUT**, 590s, exit 124. TransitionFinder accepted one complete arbitrary initializer and 19 unchanged-step transitions, so the original unassigned-`vol` encoding error was removed. BoundedChecker emitted no `State 0` outcome before timeout; no preservation result was obtained. `retention-combined-preservation.log`. |
| Strong rich-record arbitrary-state closure | **TIMEOUT**, 590s, exit 124, again before any `State 0` invariant outcome. Its last detailed debug messages are `Step #0, transition #0` and `Translating to SMT`; no action preservation was observed. `retention-combined-preservation-final.log`. |
| Isolated rich-record projection | **INTERRUPTED / NON-PASS** after the same pre-`State 0` stall, with parent approval to avoid a redundant timeout and try scalar columns. Used only `stutter` with zero steps; no implication result. `retention-combined-projection-final.log`. |
| Full scalar-column real init | **PASS**, one VC, 35.433s reported; same full strengthened invariant extensionally. `retention-combined-leaf-base.log`. |
| Full scalar-column closure | **INTERRUPTED / NON-PASS**, harness hard deadline at 15:54Z, before the 590s command limit; again no `State 0` invariant outcome. `retention-combined-leaf-preservation.log`. |
| Smaller named instance | **Typecheck + 8 deterministic tests PASS ONLY**. No real-init, preservation or projection SMT obligation was started for it before the harness deadline. |


The initial failed candidate bytes are retained as
`results/retention-combined-initial-source.qnt` (copy them back beside the original
model to reproduce that historical attempt). Diagnostic output directories are
retained under `results/retention-combined-diagnostics`; they were moved out of
the worktree root without editing their contents. The first aborted/default-heap
launch and import/constant failures are retained as separate logs, not counted as
successful obligations.

## Equivalent scalar-column encoding

`retention_combined_leaf.qnt` retains exactly the strengthened full-domain
predicate and original operational actions, but does not select record-valued
image-map columns. Each Header/Cert component is independently selected as an
integer map, and records are reconstructed only afterward. Its `typedHeader` and
`typedCert` factor the original finite Cartesian-set membership into field bounds.

This factorization is extensionally exact: a Header is in the tuple-mapped
`hdrDomain` iff its `h`, `r`, `v`, and `salt` projections lie in the four factor
sets. For the reverse implication choose that very projection tuple; applying
`header` returns the original fixed-field record. The same five-projection
argument applies to Cert. Function-set membership is equivalently exact keyset
membership plus pointwise codomain membership. Thus replacing
`certs in regions.setOfMaps(certDomain)` with exact keys plus `typedCert` for every
region changes no admissible image. All other invariant conjuncts, the complete
576-tag powerset, and all 24 output records remain unchanged.

The inverse initializer proof is unchanged: project any invariant-state record
into its scalar columns, choose those finite maps, and reconstruct exactly that
state. No convenient reachable examples or safety/action guards are introduced.
This is a representational optimization, not a smaller theorem. Its real-init
check passes (35.433s, one VC), typechecking passes, and the same six positive/two
candidate-control tests pass. Closure results are separately accounted.

## Obligation construction

`retention_combined.qnt` defines an explicit leaf-wise symbolic Cartesian generator
for arbitrary states, not an enumeration of convenient reachable examples.
Independent finite maps select each scalar field in both images, each body/header,
each active reference, each certificate/reference, and each proposal intent. It
also selects arbitrary subsets of the complete finite tag/output domains. The
reconstructed images are filtered by `invAt`; `proof` is exactly `invAt` applied
to the model's six state variables.

The inverse construction is direct: for any state satisfying `proof`, take each
chosen map column to be its corresponding image field, take `clock = birth`,
`ts = tags`, `os = outputs`, and `ok = callbackOK`. Every choice belongs to its
specified finite domain because `typedImage`, `typedRef`, and the set-domain
clauses are part of `proof`. Reconstructing these fields returns exactly the
original records (including unused physical positions and absent-reference
payloads). Thus the arbitrary initializer covers **every** state satisfying this
stated invariant, not only reachable states. Independent arbitrary unreferenced
positions are deliberately not normalized to fresh/empty storage.

The initial generator has 72 possible header records (`h,r in -1..1`, value
`0..3`, salt `0,1`) and 288 certificate records (the same fields plus kind
`-1..2`). These deliberately include unused-position garbage combinations as well
as real admitted records. Body generation is `0..4`, body/Ref ghost birth `0..6`,
status `0..2`; absent Ref indices are `-1`, body indices `0..2`, certificate indices
`0..3`. Scalar lock/VC rounds include `-1`; zero means absent semantic value.
Every image map has exactly its declared keyset. The initial tag universe has
3,456 records and the output universe 24 records. The powersets are **symbolic
set choices**, not a disk list of all subsets or all whole-image states.

Required checks are separately retained: actual `init => proof`; arbitrary
`proof` state and the **unmodified** `step => proof'`; and `proof => safety`.
Depth one in the middle check is an induction obligation, not one-step reachable
sampling. A timeout, encoding error, counterexample, or omitted obligation is not
a proof.

Here the imported `safety` means **both images' reference/certificate/lock
coherence**, the callback acquisition-identity monitor, valid local semantic
outputs, and no conflicting local PC output at one `(height,round)` or local
decision output at one height. It is not cross-node decision agreement. Even a
completed induction would cover arbitrarily long executions only within the
stated finite domains and the frozen model's oracle/admission/storage premises.
The existing [RETENTION.md](RETENTION.md) source mapping and trusted-boundary
qualifications remain in force: exact symbolic identities, verified certificate
admission, trusted height transition, whole latest committed-image recovery, and
successful ordinary storage operations. No physical backend, poison/error-path,
machine-u64, allocator-byte/RSS, transport or Rust whole-program theorem is added.

## Strengthened candidate

The final candidate adds only state predicates, not operational action guards:

* Every active body reference has an admitted round/value domain. Intent birth is
  positive and at most the ghost clock, its stored generation is still zero, and
  its candidate value is valid. This closes the intent-completion gap above.
* Each image's height is at least every published output height. At the same
  height it keeps every published decision value; it cannot retreat behind a
  published PC round, and at that round its PC is the published value.
* Working height is at least committed height; at equal height working round is
  at least committed round. Checkpoint/crash equality is not assumed at every
  state, only required by the original publication actions.

The tag universe is now the complete 576-element correlated admitted-tag domain:
`height 0..1`, header height equal to tag height, header round `0..1`, value
`1,2,3`, salt `0,1`, generation `1..4`, birth `1..6`. This removes impossible
garbage-header tag combinations, not operationally possible exports. These
membership conditions are explicit in the invariant and must themselves be
preserved by the original step. Unreferenced body/certificate garbage remains
independent, with the original 72-/288-element domains.

`weakProof` retains the first candidate for the abstract controls. `proof` is the
strengthened candidate. `proofAtom` is exactly the Boolean equality
`proof == true`; this does not weaken the statement or add an assumption to step,
and is used to request an unsplit top-level Boolean check from Apalache's VC generator.
`projectionAtom` states the separate implication to the imported original safety.

## Observed candidate weaknesses and nonvacuity

The first typed candidate copied the original `inductive` shape. Two deterministic
**abstract arbitrary-state** controls pass and show it is not inductive:

* `missingOutputImageLinkTest`: a coherent current/checkpoint image has PC value 2,
  while its internally non-equivocating ghost output history records value 1 for
  the same height/round. The candidate holds before unchanged `publishPC`; adding
  the current value then violates local non-equivocation. This state need not be
  reachable: finding it refutes arbitrary-state induction of that candidate, not
  safety of the operational model.
* `missingIntentBirthBoundTest`: a reserved valid proposal body with ghost birth 0
  satisfies the original intent clauses. Unchanged `completeProposal` turns it
  into an active reference, which requires positive birth. The candidate therefore
  also needs a positive/bounded intent birth clause.

These are **incomplete-candidate counterexamples**, not demonstrated reachable
operational counterexamples. Exclusion by a proposed stronger predicate alone
does not mechanically establish unreachability; that would require completed
base-and-closure checks for that predicate (or a separate checked argument).

Six deterministic positive witnesses pass for the **final strengthened candidate**:
all three body roles filled with distinct IDs (including both competing valid IDs),
delayed old-round pending callback after checkpoint/crash and an actual decision
output, exact-header same-slot reuse with a new generation/birth, rejection of that
old callback, PC publication followed by a different current SLOT while VC retains
the first value, and a real reserved intent surviving checkpoint/crash then
completing with a fresh positive generation. Both abstract controls also pass,
including rejection of their starting states by the stronger candidate. These
**eight tests** are nonvacuity/control evidence, not exhaustive state exploration.
Final typechecking succeeds. See `results/retention-combined-*-final.log`.

The first two test attempts failed because re-exported imported constants were
not rebound in the test module; the exact import/constant errors are retained.
Reimporting the wrapper with all eight explicit original parameters resolves
that test harness problem. The direct wrapper main had the same unbound `MAX_H`
problem in one capped SMT base run; `retention_combined_ok` explicitly rebinds all
eight parameters at the outer verification boundary. That error log is retained.
No production guard was changed.

## Resource and tool accounting

The dedicated verifier endpoint is local `localhost:8922`. The corrected launch
uses `JVM_ARGS='-Xmx3g -XX:ActiveProcessorCount=2'`, the installed Java 25 and Quint
0.35.0/Apalache 0.62.4, a shared admission lock, and a 590-second per-command
limit with a 10-second kill grace. `JAVA_TOOL_OPTIONS=-Xmx3g` by itself is
**insufficient**: Apalache's launcher appends its default `-Xmx4096m` unless
`JVM_ARGS` explicitly contains a heap option. One exploratory base check completed
under that mistaken launcher default; the first preservation launch was
interrupted and its owned Java process stopped when this was detected. Their
logs are retained but are not counted as correctly capped final evidence.
No package/tool install, global configuration change, production key, database,
node, external network or STP operation is involved.

## Reproduction

From `tenderlink/formal`, use new output log names rather than overwriting this
evidence. The initializer of the latter two commands is the complete symbolic
arbitrary-state generator described above, not the ordinary operational init.

```sh
export Q=/home/sam/dev/crosslink_monolith/tenderlink/formal/node_modules/.bin/quint
export JAVA_HOME=/usr/lib/jvm/java-25-openjdk
export PATH="$JAVA_HOME/bin:$PATH" TMPDIR=/var/tmp
export JVM_ARGS='-Xmx3g -XX:ActiveProcessorCount=2'
export JAVA_TOOL_OPTIONS='-XX:ActiveProcessorCount=2'
check() {
  flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock \
    timeout -k 10 590 "$Q" verify retention_combined.qnt \
    --main retention_combined_ok --server-endpoint localhost:8922 --verbosity 2 "$@"
}
check --invariant proofAtom --max-steps 0
check --init arbitraryInit --invariant proofAtom --max-steps 1
check --init arbitraryInit --invariant projectionAtom --max-steps 0
"$Q" typecheck retention_combined.qnt
"$Q" test retention_combined_tests.qnt --main retention_combined_tests \
  --max-samples 1 --seed 1 --verbosity 2
"$Q" test retention_combined_tests.qnt --main retention_combined_candidate_controls \
  --max-samples 1 --seed 1 --verbosity 2
```

A timed-out Quint client may leave its owned Java server alive: verify ownership
and endpoint before stopping that exact process. Do not kill another session's
server, reuse another proof endpoint, or count cleanup as a proof pass.

## Separately named smaller instance — not an induction result

`retention_combined_small.qnt` / `retention_combined_small_tests.qnt` retain the
scalar-column construction, three body positions, four regions, three roles,
both valid IDs plus invalid ID3, both header salts, and rounds0/1. They explicitly
reduce height to `{0}`, generation allocations to1..3, and the global ghost birth
clock to0..3. The complete tag universe has108 records; outputs have12 records.
Unused payload fields remain arbitrary within the corresponding scalar domains;
there is no convenient-reachable-state list or added safety/action guard.
`MAX_H=0` makes higher INIT disabled, so no height-reset conclusion can be drawn.
The three-distinct-body-role test uses all three acquisitions; separate tests
exercise exact-slot reuse, delayed callback acceptance/rejection, old-round PEND,
actual PC/decision publication, and reserved intent completion.

Only typechecking and six positive/two incomplete-candidate-control tests were
executed for this instance. **Its base, closure and projection are NOT CHECKED.**
No reduced-domain induction certificate is claimed. The harness issued a hard
120-second shutdown warning at15:54Z despite the parent's later wall-clock budget;
the running full scalar proof was stopped, evidence retained, and this qualified
report finalized. No new proof was started after that warning.

All original models/reports/shared manifests remain unchanged. Source and new
result hashes are in `results/retention-combined-sha256.txt`; the original imported
model SHA-256 is `ee3a5f1340e8833a28662fc1596150cef2f2c892411554fe1a8add4d9106018c`.
The new files are a reproducible encoding/invariant follow-up, not a safety
certificate for the combined abstraction, the unbounded protocol, or Rust.
