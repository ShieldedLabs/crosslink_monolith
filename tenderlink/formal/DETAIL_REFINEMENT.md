# Original detailed-model finite refinement obligations

**Inductive correspondence was not established.** Actual initialization and
12 deterministic controls passed. The original arbitrary-state preservation
query timed out before any state result. Its didStep follow-up terminated
without a terminal checker/shell status. One final, equivalence-preserving
signed-history generator attempt timed out at its 590-second cap (observed
exit 124). Both optimized attempts recognized all 18 alternatives and passed
the trivial State 0 monitor check, but completed no State 1 invariant check.
No safety counterexample was produced, and neither full closure nor a complete
one-step projection lemma follows. All artifacts and limitations are retained;
the candidate is not asserted to be an inductive theorem.

## Exact scope

`detail_refinement.qnt` imports **the original, unchanged** `engine.qnt` with four
members, weights `[3,3,1,1]`, faulty members `{2,3}`, rounds `{0,1}`, and two
competing nonnil IDs `{1,2}` (both valid), plus nil `0` and absent `-1` where
appropriate. Height and configuration are fixed. No counters are added to the
model, and no execution-length bound is part of the candidate invariant.
There are two correct members, of total weight 6, not a one-correct-member or
one-value simplification. The strict faulty-weight premise is `3*2 < 8`.
Both round leaders (0 and 1) are correct in this instance; both Byzantine
identities still have all conflicting PV/PC records available. No three-round
extension was attempted after the two-round preservation timeout, and no claim
covers a genuinely later older-polka unlock or a Byzantine-proposer round.

The original operation guards and `fullStep` are imported verbatim; the new
`step` only records the preceding state alongside `d::fullStep`. It does **not**
add correspondence, agreement, reachability, or admissible-next conditions.
The `check(ok)` assertion helper is used only in deterministic tests; it is
absent from `step`, original `fullStep`, and the arbitrary-state initializer.

This is formal model work, not a Rust refinement proof. In particular it does
not cover the separate permissive-validity extension: the original model
requires Invalid verdicts to be objectively invalid, and original receive does
not propagate every fresh same-ID Valid verdict into a non-adopted current
slot. Those existing undercoverage points remain unchanged. No real keys,
packets, databases, nodes, or transport are exercised.

## Intended obligations and non-circularity

1. Actual original initialization implies `inv`, the projection's initial
   state, and decision-certificate observation.
2. Every **arbitrary** state satisfying `inv`, followed by original `fullStep`,
   still satisfies `inv` and has a legal projected kernel transition (or stutter).
3. The actual projected initial state is `kernel.qnt`'s weighted kernel initial
   state. `kernelNext` is the relational transcription of its complete PV, PC,
   round-entry, and stutter actions; equality with the entire updated image
   checks every frame condition, not just the fresh-vote guard.
4. Every nonnil observed decision has an authenticated same-value PC quorum,
   independent of the observer's current round.

The candidate `inv` contains finite typing, authentication of retained rows,
correct signing once, no correct future history, exact own/current-history
correspondence, phase-before-PC, lock/VC provenance and ordering, justified
header provenance, and pending decision provenance. It contains **no global
agreement, polka uniqueness, certificate agreement, or decision lock barrier**.
It does not assume the desired transition property. Consequently successful
closure would establish the candidate without assuming the agreement outcome.
Agreement can then follow from the separately checked finite kernel, subject
to the explicit relational-transcription boundary above.

`beforeKernel` is monitor-only state. The arbitrary-state initializer initially
sets it to the chosen state's projection, so the initial monitor pair is a
stutter. Every original next action overwrites it with its actual pre-state's
projection; its earlier contents cannot restrict a next step. Thus it need not
be independently havoced for the one-step obligation.

The source-level action mapping underlying `kernelNext` is:

| Original detailed action | Kernel action and structural premises |
|---|---|
| `castPV` | `prevote`: own/current-history equivalence rules out an earlier current PV; admitted header typing makes `vr` strictly older; `justified` authenticates that polka. Nil needs no lock permission. |
| `polka`, phase Prevote | `precommit`: phase gives own PV and no own PC; history equivalence supplies prior PV and freshness; authenticated current rows lift the row quorum to actual history. Lock and PC update together. |
| `polka`, phase Precommit | Stutter: VC changes but projected lock/history do not. |
| `nilPC` | `precommit(nil)`: phase/own-history premises supply prior PV and PC freshness; lock is unchanged. |
| `receive`, all structured delivery wrappers, `arbitraryFrame` | `enter` if `jumpRound` increases; otherwise stutter. Only one node changes and newly signed ENTER metadata is projected away. |
| `timeoutRound` | `enter` to the strictly larger round; lock and vote history survive. |
| `publish`, `pinRow`, `receiveDecision`, validation, `decide`, `recover`, `stutter` | Stutter on projected vote histories, rounds and locks. Decision observation is checked separately. |

`kernelNext` is deliberately explicit about the transcription boundary: it is
not an independently imported action theorem. With `BrokenLock=false` and
`WeakQuorum=false`, each disjunct is obtained from `kernel.qnt:57–92` by replacing
its pre-state variables with `a` fields and all primed assignments with equality
to the full `b` image. The existential domains are exactly its `Correct`,
`Values`, and `Rounds`; the quorum weights are identical. This yields the same
relation by substitution, including each action's unchanged-variable clauses.
The original detailed transition itself is imported, not transcribed.

## Finite-domain completeness of the arbitrary initializer

`typedAt` requires exactly the two correct node-map keys and exactly the four
member keys in each PV/PC row. Every integer, header, row entry, history record,
and ENTRY record has an explicit finite domain. Booleans have their full
intrinsic boolean domain. `voteUniverse` enumerates all member/round ENTER-nil,
PV, and PC records; `headerUniverse` enumerates both nonnil IDs, every strictly
older-or-absent validRound, and both header salts. Inactive slot/pending headers
may additionally be `noHeader`.

`arbitraryInit` chooses each scalar or header column independently as a finite
map on the correct keys. PV/PC row columns are independent maps on
`correct × members`; an independent subset of `correct × voteUniverse` encodes
all ENTRY sets, with no size, distinctness, or reachability restriction. Signed
history and header history are independent arbitrary subsets of their full
universes. It then reconstructs the nested node map and filters **only in this
initializer** with exactly `invAt`.

For any state satisfying `invAt`, choose each column by projecting that state's
corresponding field; choose the row columns by `(p,q) -> nodes[p].row[q]`,
ENTRY membership by `{(p,v) | v in nodes[p].entry}`, and the two histories equal
to that state's histories. Exact key/domain typing makes every choice a member
of its nondeterministic domain. Reconstruction gives the identical state.
Conversely each retained initialization explicitly satisfies `invAt`. This is
an inverse-construction completeness argument, not an assertion that a sampled
initial state represents all states, nor an enumeration of the full state space.

The histories include arbitrary structurally consistent unreachable states.
The original fullStep retains all structured and arbitrary-frame transitions,
including losses (stutter), repeats, mixed-round evidence, and faulty conflicts.
No delivery, fairness, reliable transport, or STP premise is introduced.

## Fixed-instance translation elaboration

Direct Apalache checks encountered two documented symbolic-integer-range
limitations before producing any state result. First, even the constant roster
size appeared as `Cardinality(DOMAIN weights)` rather than an integer literal.
Changing only the extensionally equal map syntax did not help; the wrapper was
restored to the literal weight map. Second, `byzantineHeaders` uses the interval
`-1..r-1` inside a finite round fold, whose local `r` was treated symbolically.
These failures are encoding failures, not invariant counterexamples.

`detail_refinement_prepare.py` therefore operates **only on generated TLA**:

* Six occurrences of `Cardinality((detailRefinement_d_members))` become `4`.
  The script requires the exact weight-map and member-domain definitions.
  The six sites are proposer selection, the positive-size and contiguous-key
  parameter checks, receive's length bound, arbitrary-frame length choice, and
  its four-member assertion. No assertion is removed.
* With `--finite-header-rounds`, the one `-1..r-1` header interval becomes
  `{vr in {-1,0}: vr < r}`. Both caller bodies are pinned by the complete raw
  TLA SHA-256: `headerUniverse` folds over `{0,1}`, and `allFaultyHeaders` over a
  subset of the original rounds `0..1`. For each possible caller argument the
  two sets are identical. This is a finite constant-domain elaboration, not a
  next-state restriction or a reachability premise.

The script fails closed on changed module delimiters, definitions, site counts,
caller count, or (for the second rewrite) raw-module bytes. It refuses to
replace existing artifacts with different bytes. Raw TLA, intermediate
cardinality-only TLA, final finite-round TLA, and transformation receipts with
all source/output hashes are retained separately. The source model and all
operation guards remain byte-identical. The **checked artifact is the fixed
translated instance**; translation correctness and these small mathematical
substitutions remain an explicit trusted, not mechanically certified, boundary.

`proofAtom = (proof == true)` and `baseProofAtom = (baseProof == true)` are
logically identical to their underlying predicates; the equality keeps the
checker from expanding them into many independent verification conditions.

### Proof-only didStep optimization and handoff

`detail_refinement_optimized.qnt` imports the frozen wrapper without changing
its original-state generator or its imported fullStep. It adds one Boolean:
`optimizedInit = arbitraryInit and didStep'=false`;
`optimizedStep = step and didStep'=true`;
`optimizedProof = (if didStep then proof else true) == true`.
The flag appears in no protocol guard. It skips only the redundant State 0
re-proof of the initializer's own constraint. After **every** original step,
including stutter, the flag is unconditionally true and exactly `proof` is
checked. Thus a completed depth-one pass would establish the same preservation
obligation, not a weaker postcondition. Actual-init establishment remains the
separate passed base obligation.

The optimized raw TLA and its separately pinned elaboration are retained under
`results/detail-refinement-optimized-{raw,folded}/`. Its prepare script checks
the exact full raw SHA plus all monitor definitions. Four roster-cardinality
sites remain in this compilation (the unused actual-init parameter checks are
not emitted); the same one header-interval identity is elaborated. This second
preparer leaves the first raw/final TLA and their receipts unchanged.

The optimized query is **TERMINATED/INCOMPLETE**. At follow-up, its original
shell and lock holder were already gone while its timeout/Java descendants
remained; by 16:10:32Z both descendants had ended. Its log stops during the
first State 1 invariant check, with no terminal checker result, counterexample,
or shell exit status. The configured 590-second timeout is consistent with
that lifetime, but **exit 124 was not observed** and is not asserted. State 0's
trivial didStep check passed; no State 1 obligation completed. No stop signal
was sent by the follow-up. The final raw and detailed logs are now retained and
pinned. `results/detail-refinement-active-ownership.log` remains the historical
handoff snapshot; `detail-refinement-followup-ownership.log` records collection.

### Single compact signed-history generator attempt

`detail_refinement_compact_prepare.py` makes exactly one replacement in the
already elaborated didStep TLA: `ss in SUBSET voteUniverse` becomes a complete
factorized choice of the same **invariant-admissible** signed histories:

* all 28 faulty records are fixed present, as already required by `typedAt`;
* the four correct `(signer, round)` ENTER-nil records form an arbitrary subset;
* each of eight correct `(signer, round, PV/PC)` slots independently chooses
  absent `-1`, nil `0`, or either nonnil value `1,2`.

The original 56-record universe, all node columns, rows, ENTRY sets and header
history domains remain unchanged. Every byte outside this one initializer
binder is identical, including `invAt`, `fullStep`, `optimizedStep` and
`optimizedProof`. There is no new action guard, desired-outcome filter, or
reachability premise. The unchanged `invAt` still filters the reconstruction.

**Inverse completeness:** for any original `invAt(ns, ss, hs)`, extract the
correct ENTER pairs present in `ss`. For each correct PV/PC slot choose its
unique value, or absent if no record is present. The existing `structuralAt`
sign-once condition guarantees uniqueness; `typedAt` guarantees the record
universe, complete faulty subset, and value domains. Every record is either
faulty, correct ENTER, or a correct PV/PC slot, so reconstruction returns
exactly `ss`. All other columns are chosen as in the original initializer.
Conversely every retained compact initialization satisfies the same `invAt`
and is selectable by the original arbitrary subset initializer. Thus the two
initializers admit exactly the same detailed states, not merely the same
reachable states. The Cartesian choice has `16 * 4^8 = 1,048,576` signed
histories before the unchanged remaining invariant constraints; no state-space
enumeration claim is made for the complete detailed state.

The preparer requires exact input SHA-256
`c3c6369f06fcbeca8a8bcc8cf39595949a797d38a12da652085d3e20bcf8b8a3`.
Its output is
`e941c7f139ca454160fadc10715750d5d9ef1f46e888d24be6d4d2d7c75e14c7`.
An inverse text-replacement test verifies that no other bytes changed.
`detail_refinement_compact_test.py` checks all 65,536 independent vote maps and
all 16 independent ENTER subsets (factorized, not their full Cartesian product),
invalid-history controls, raw preservation, idempotency, changed-input rejection,
and changed-output refusal. These tests and Apalache typechecking passed.
The inverse argument remains an explicit mathematical trust boundary; Python
round trips and typechecking do not themselves prove transition preservation.

## Results and exact reproduction

| Obligation / control | Observed result |
|---|---|
| Quint typecheck and deterministic controls | PASS, **12 tests**: four actual original-action runs (old-round decision after round advance/recovery; nil retains lock; late VC without a new lock; decision for the other nonnil ID), plus eight pure relation sensitivity controls in `detail_refinement_tests.qnt`. The latter are explicitly not reachable detailed-state traces and do not prove equivalence to the separately imported kernel. |
| Generated-TLA elaboration self-tests | PASS: exact final output SHA, raw preservation, idempotent rerun; changed weight, cardinality-site count, fullStep, header interval, extra guard, and changed-output overwrite are rejected. |
| Actual original init implies `baseProofAtom` | PASS, one SMT verification condition, final finite elaboration. Includes `inv`, decision-certificate observation, monitor stutter, and exact projected kernel initial image. |
| Arbitrary `inv` state plus original fullStep preserves `proofAtom` | **INCOMPLETE**, timeout after 590 seconds (exit 124). One initializing transition and 18 next alternatives encoded; State 0 invariant checking began, but no state result was reported before the cap. See `detail-refinement-preservation.log`. |
| Arbitrary `inv` state plus original fullStep implies the projected relation only | **CANCELLED/INCOMPLETE** for the optimized full attempt. State 0 and two State 1 checks passed, but not all alternatives completed; no one-step lemma is claimed. See `detail-refinement-projection.log`. |
| Proof-only didStep optimized full-preservation query | **TERMINATED/INCOMPLETE**. State 0 passed; first State 1 check did not finish. No terminal checker/shell status or counterexample. Both inherited processes are gone; no theorem. See `detail-refinement-optimized-preservation.log` and `detail-refinement-followup-ownership.log`. |
| Compact signed-history generator validation | PASS: Apalache typecheck, exact single-binder diff, factorized inverse round trips and fail-closed fixtures. Validation of the encoding is not a transition-preservation result. |
| Compact signed-history full preservation | **TIMEOUT/INCOMPLETE**, configured 590-second cap, observed shell exit **124**. All 18 alternatives and one VC recognized; trivial State 0 passed, but no State 1 invariant check finished. The first enabled transition was still being checked. No counterexample and no closure/projection theorem. See `detail-refinement-compact-preservation.log` and its `-detailed.log`. |

The base log is `results/detail-refinement-base-v2.log`; original test logs are
`detail-refinement-tests.log`, `detail-refinement-relation-tests.log`, and
`detail-refinement-elaboration-tests.log`. The follow-up independently reran all
12 unique tests and original elaboration fixtures: see
`detail-refinement-followup-tests.log` and
`detail-refinement-followup-elaboration-tests.log`. It verified all 38 inherited
pins before updating this report. Exact invocations are retained in
`results/detail-refinement-commands.log` and
`results/detail-refinement-followup-commands.log`.
The complete preservation outcome is retained separately; an unfinished check
is not a theorem. No Rust tests, production execution, or whole-node property
are part of these results.

The tools are the existing Quint 0.35.0 and Apalache 0.62.4 installations, with
Java 25. Every heavy invocation uses the shared memory/performance admission
lock, a 3-GiB effective heap (`JVM_ARGS`, not merely `JAVA_TOOL_OPTIONS`), two
active processors, and a hard timeout of at most 590 seconds plus a 10-second
kill grace. The assigned compilation server endpoint is `localhost:8924`;
checking the retained TLA runs Apalache directly and starts no extra server.

Key final commands, from repository root (see the command log for compilation
and historical failed attempts):

```sh
Q=/home/sam/dev/crosslink_monolith/tenderlink/formal/node_modules/.bin/quint
A=/home/sam/.quint/apalache-dist-0.62.4/apalache/bin/apalache-mc
LOCK=/home/sam/.cache/serenum_release/memory-perf.lock
export JAVA_HOME=/usr/lib/jvm/java-25-openjdk
export PATH="$JAVA_HOME/bin:$PATH"
export JVM_ARGS='-Xmx3g -XX:ActiveProcessorCount=2'
export TMPDIR=/var/tmp

python3 tenderlink/formal/detail_refinement_prepare.py \
  tenderlink/formal/results/detail-refinement-compile.log --finite-header-rounds
python3 tenderlink/formal/detail_refinement_prepare_test.py

TLA=tenderlink/formal/results/detail-refinement-folded-v2/detailRefinement.tla
flock -s -w 120 "$LOCK" timeout -k 10s 300s "$A" check \
  --init=init --next=idle --inv=baseProofAtom --length=0 "$TLA"
flock -s -w 120 "$LOCK" timeout -k 10s 590s "$A" check \
  --init=arbitraryInit --next=step --inv=proofAtom --length=1 "$TLA"

# Single complete-generator optimization; same full preservation obligation:
python3 tenderlink/formal/detail_refinement_compact_prepare.py
python3 tenderlink/formal/detail_refinement_compact_test.py
COMPACT=tenderlink/formal/results/detail-refinement-compact/detail_refinement_optimized.tla
flock -s -w 120 "$LOCK" timeout -k 10s 90s "$A" typecheck "$COMPACT"
flock -s -w 120 "$LOCK" timeout -k 10s 590s "$A" check \
  --init=optimizedInit --next=optimizedStep --inv=optimizedProof --length=1 "$COMPACT"
```

A one-step check from the **arbitrary invariant initializer** is a preservation
obligation, unlike a one-step bounded search from the actual initial state. It
would support induction only together with the passed base obligation and the
explicit complete-initializer argument. It does not become a pass merely
because the checker accepts or starts encoding it.
