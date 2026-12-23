# Detailed-model action decomposition follow-up — issue #428

This is an additive follow-up to `DETAIL_REFINEMENT.md`. Historical artifacts,
including unsuccessful attempts, are not replaced. The baseline is
`7864220dc101683fea8203b50399764fe64e9058`; `engine.qnt`, the original candidate and
its original arbitrary-state generator remain unchanged.

## Completed obligations

**The complete four-alternative voting group preserves the original candidate,
kernel projection and decision provenance:** `castPV(p,false)`, `castPV(p,true)`,
`polka(p)` and `nilPC(p)`, for either correct participant, over the complete original
candidate-admissible finite domain. **Whole-`fullStep` induction remains unproved.**

The completed checks establish these scoped statements:

| Action / postcondition | Encoding | Result |
|---|---|---|
| `castPV(p,false)` / original `projection` | Original compact artifact, additive wrapper only | PASS, 247.298s; State 1 completed; NoError, shell 0 |
| `castPV(p,false)` / original `inv AND projection AND decisions` | Equivalent certificate-membership and ENTRY factorization | PASS, 269.783s; State 1 completed; NoError, shell 0; peak child RSS 7,576,848 KiB |
| `polka(p)` / original `inv AND projection AND decisions` | Constructive initializer, same original full postcondition | PASS, 196.922s; State 1 completed; NoError, shell 0; peak child RSS 5,160,240 KiB |
| `castPV(p,true)` / original `inv AND projection AND decisions` | Constructive initializer | PASS, 164.104s; State 1 completed; NoError, shell 0; peak child RSS 5,043,512 KiB |
| `nilPC(p)` / original `inv AND projection AND decisions` | Constructive initializer | PASS, 195.654s; State 1 completed; NoError, shell 0; peak child RSS 4,823,576 KiB |

Taking the disjunction of the four separate full-post obligations establishes
exactly `DRVoting` preservation. It covers every modeled correct PV/PC-signing
alternative, including both timeout choices and Polka's late-VC/no-new-PC case.
It does not assume, or prove, that receive/metadata actions preserve the candidate.

All start from **every** state admitted by the original arbitrary `invAt`
initializer, not just reachable states. All raw detailed logs explicitly find
an enabled initializer and an enabled next transition. Complete projected kernel
image equality checks all frame conditions. The first query does not use
`--no-deadlock`; subsequent selected-action queries disable deadlock reporting for
action decomposition, without suppressing invariant or enabledness checks.

These scoped action results do **not** establish closure/projection of untested
actions, full induction, or any Rust refinement. No reachable protocol
counterexample was established.

Raw evidence: `results/followup-detail-pvready-projection-v2.log`,
`results/followup-detail-decomposed-v2/pvready-raw/`,
`results/followup-detail-pvready-full-v2/{console.log,raw/detailed.log}`, and
`results/followup-detail-polka-full/{console.log,raw/detailed.log}`.

### Incomplete grouped obligation and nonvacuity control

- **Local-eight full preservation: TIMEOUT / INCOMPLETE.** The checker found all
  eight alternatives. State 1 checks at indices 0, 1 and 2 completed; index 3 was
  enabled and still being checked when the 590-second cap returned exit 124.
  Peak child RSS was 5,385,388 KiB. No group theorem and no separately named action
  theorem are inferred from that partial-index log. Evidence:
  `results/followup-detail-local-full/{console.log,raw/detailed.log}`.
- **NilPC nonvacuity: EXPECTED MONITOR FAILURE.** From the same complete constructive
  initializer, `DRNilPC` refutes the deliberately false `DRNeverStep` property at
  State 1, exit 12, in 24.401s. Both init and next are explicitly enabled. The raw
  two-state ITF trace has `didStep=false -> true`; correct participant 1 moves from
  phase 1/ownPV 2/ownPC -1 to phase 2/ownPV 2/ownPC 0. The falsified assertion says
  no step ever happened, **not** that protocol safety or the candidate failed.
  The arbitrary prestate is not asserted reachable. The full countertrace is kept
  at `results/followup-detail-nilpc-nonvacuity/raw/violation1.itf.json` alongside
  the checker log and other raw formats.

## Domain and untouched behavior

The domain is unchanged from the earlier detailed obligation:

- Four members; weights `[3,3,1,1]`; faulty members `{2,3}`.
- Two honest participants `{0,1}`, total weight 6; `3*2 < 8`.
- Two rounds `{0,1}`; both round leaders are honest in this instance.
- Both competing nonnil body IDs `{1,2}`, both valid; nil `0`, absent `-1`.
- All candidate-admissible histories, including unreachable ones; no bounded
  execution length enters the candidate. The check uses one transition for induction.
- Header salts, arbitrary node columns, rows, ENTRY subsets and histories retain
  their original domains. No adversarial delivery choices are removed from the
  original `fullStep`. A selected branch is an obligation decomposition only.

The original validity-oracle restrictions, two-round limitations and absence of
physical storage/Rust execution correspondence remain exactly as previously reported.

## Additive decomposition

`detail_refinement_decompose.py` checks the exact frozen compact TLA SHA-256,
then adds 18 action wrappers and five independent postcondition wrappers before
the existing module terminator. Removing those additions returns the original
bytes exactly. Every action calls the original compiled operator. Every wrapper
captures the real pre-image and unconditionally sets the proof-only `didStep`
monitor true. Neither `invAt` nor a desired postcondition is a next-state guard.

The 17 structured alternatives follow by distributing their original outer finite
existentials over disjunction; unused choices have nonempty fixed domains. The
18th wrapper calls the complete original `arbitraryFrame`. Together the wrappers
have the same transition relation as the original step. This is an explicit
mathematical distribution argument, not a mechanically certified compiler theorem.
`detail_refinement_decompose_test.py` checks the exact preserved prefix, unique
final terminator, original alternative inventory, no postcondition guards,
fail-closed input pins and changed-output refusal.

## Equivalent finite membership preparation

`detail_refinement_membership_prepare.py` adds two optional encodings, without
changing original protocol operators or their guards:

1. `cert(ss,r,k,v)` becomes an explicit strict weighted sum of the four exact
   record-membership bits. For `ss subseteq voteUniverse`, the original filtered
   signer set is exactly `{p in {0,1,2,3}: vote(p,r,k,v) in ss}`. Weights and total
   are `[3,3,1,1]` and 8, so the original condition is precisely `3*mass > 16`.
   `invAt` includes this domain condition; if typing fails, both original and
   rewritten full invariants are false. The rewritten full postcondition also
   includes typing. There is no assumption that the desired postcondition holds.
2. An arbitrary subset of `correct × voteUniverse` becomes two independent arbitrary
   subsets of `voteUniverse`, selected by recipient 0 or 1. The inverse is
   `({0} × entry0) union ({1} × entry1)`. This admits exactly the same node ENTRY
   images, including arbitrary unreachable/non-authenticated ENTRY sets allowed by
   this candidate. No entry-size, signer-distinctness or reachability filter is added.

Every other generated byte is unchanged. The preparer pins its input and emits
full old/new text, hashes and scope in a receipt. Tests reverse exactly all three
text replacements; exhaust the four certificate-membership bits independently for
all rounds/kinds/values with empty/full irrelevant evidence (384 cases), check
strict quorum sensitivity, and check each ENTRY element's four ownership patterns
(224 cases) plus empty/full sets. These are encoding regression fixtures; the
factorized inverse arguments, not a claimed `2^112` enumeration, justify coverage.
Generated-TLA translation/elaboration remains an explicit trusted boundary.

## Constructive initializer preparation

`detail_refinement_constructive_prepare.py` further removes **only initializer
conjuncts already guaranteed by every generated choice**. The original `typedAt`,
`structuralAt`, `invAt`, full postcondition and all protocol operations remain in
the file unchanged (apart from the separately described membership certificate
helper). The remaining structural conjunction is copied exactly as
`DRStructuralCore` and used only in the initializer.

Why these removed checks are tautologies of the generator, without assuming
reachability or the desired postcondition:

- The node map is built with exactly `correct` keys; each row with exactly
  `members` keys. Every scalar/header/Boolean column is chosen from the exact
  corresponding finite domain in `typedAt`. ENTRY is an independent subset of
  the exact vote universe for each node.
- Signed history is the full fixed faulty subset plus typed correct ENTER records
  and one absent/nil/value choice for each correct `(signer,round,PV/PC)` slot.
  Thus it is a subset of the 56-record universe, contains all 28 faulty records,
  and signs at most once per correct slot. The record classes are disjoint.
- Header history is an arbitrary subset of the 12-record header universe.
  `allFaultyHeaders` is empty in this exact two-round instance: leaders 0 and 1
  are correct. This emptiness must be re-established if the round/fault domain changes.
- All non-tautological structural constraints remain, including no-future history,
  current own/history equivalence, phases, row authentication, locks, VC, slot and
  pending provenance, justification and decision metadata. No new predicate is
  added as a next-state guard.

Conversely every original `invAt` state has the original column extraction and
compact-history inverse, so all retained choices still exist. This is equal-domain
construction, not a reduced domain or an overapproximation. Tests reverse the
initializer edit and copied definition exactly, check all 65,536 vote maps,
and reject drift in the round bound, faulty leader set, own-vote domain,
sign-once generator, initializer constraint, original step and full postcondition.
The source-level Quint constructor-domain control independently checks the universe
sizes and empty faulty-header set. These fixtures do not certify the compiler.

## Pointwise helper encoding and action groups

`detail_refinement_pointwise_prepare.py` expresses two proof helpers using fixed
finite membership tests. It keeps exact reference copies of the previous helper
bodies in the generated module and changes no protocol operation or `kernelNext`.

- For each correct signer/round/kind, having at most one value in the filtered
  history image is equivalent to every two present values in `{0,1,2}` agreeing.
- For history contained in `voteUniverse`, projecting PV/PC by filtering records
  and mapping their fields equals filtering `members × rounds × values` by
  membership of the corresponding exact vote record. Node round/lock maps stay
  byte-identical.

**Only the WHOLE `inv AND projection AND decisions` postcondition is supported
by this helper-equivalence argument.** The original type conjunct is retained:
if it fails, both whole postconditions fail; if it holds, the helpers agree.
Do **not** treat the rewritten standalone `DRProjectionPost` or `DRStructurePost`
as automatically interchangeable with the original predicates outside typed
states. The earlier projection-only PASS used the unchanged original helper,
not this encoding. The initializer remains complete by the separate construction
argument above; desired postconditions never become guards.

Tests restore both old helper bodies exactly, including their reference copies,
and compare 64 local sign-once membership patterns (32 deliberate equivocation
rejections) and every history atom plus empty/full histories. Additional Quint
controls execute the corresponding original projection and source-form sign-once
expressions. These are factorized checks, not full-state enumeration.

`detail_refinement_groups_prepare.py` adds exact disjunctions partitioning all 18
original alternatives:

- **Local (8):** publish, timeoutRound, pinRow, decide, recover, validate,
  validatePending, stutter.
- **Voting (4):** PVReady, PVTimeout, polka, nilPC.
- **Delivery (6):** certificate, single vote, row, header, decision, arbitraryFrame.

A group is claimed complete only after terminal success for the whole disjunction,
or separate completed full-post proofs for **every** member branch, with raw
enabledness evidence for each. Voting is established by the latter route. Merely
completing some intermediate State 1 checks is not a completed group theorem.

## Controls and failures retained

- Original Quint typecheck and all 12 detailed reachability/relation tests pass
  again in `results/followup-detail-quint-tests.log`. Four are reachable original
  action traces, including decisions for both body IDs; eight are pure relation
  sensitivity controls, not reachable protocol counterexamples.
- Decomposition fixtures pass in `followup-detail-decomposition-tests-v2.log`.
- Membership fixtures pass in `followup-detail-membership-tests.log`.
- The final integrated local check passes all four Python transformer suites,
  shell syntax, both Quint typechecks and **22 deterministic case executions / 18
  unique cases** (12 original plus six new encoding cases; four imported original
  traces execute twice). Exact output: `results/followup-detail-final-tests.log`.
- Every inherited detailed-refinement checksum passes unchanged, including the
  original model/candidate, old receipts and historical logs:
  `results/followup-detail-inherited-pins.log`.
- The first resource runner tried missing `/usr/bin/time` and returned 69 before
  launching a checker. The corrected runner uses Python's `resource` module.
  The failed console remains at `followup-detail-pvready-full/console.log`.
- An initial encoding-test import referenced non-exported `d::Vote`/`d::vote` and
  failed typechecking; an explicit pure constructor/type import fixes it. An
  initial pointwise preparer matched the wrong indentation and refused before
  producing an artifact; the corrected exact site match passes. Both failed and
  corrected logs are retained; neither was a protocol counterexample.
- The first generated decomposition put additions after a partially retained TLA
  terminator. Apalache reported `Operator DRPVReady not found`; shell exit 255.
  This was an encoding failure, fixed by locating the complete terminator line,
  not a model failure. The exact bad artifact/log remain under
  `followup-detail-decomposed/` and `followup-detail-pvready-projection.log`.
- A first terminator-position fixture used an off-by-one line index and failed;
  the corrected byte-offset fixture passes. Both test outputs are retained.

## Reproduction and resource discipline

From the repository root:

```sh
python3 tenderlink/formal/detail_refinement_decompose.py \
  --out tenderlink/formal/results/followup-detail-decomposed-v2
python3 tenderlink/formal/detail_refinement_decompose_test.py
python3 tenderlink/formal/detail_refinement_membership_prepare.py
python3 tenderlink/formal/detail_refinement_membership_test.py
python3 tenderlink/formal/detail_refinement_constructive_prepare.py
python3 tenderlink/formal/detail_refinement_constructive_test.py
python3 tenderlink/formal/detail_refinement_pointwise_test.py

# NEW output paths are required. The runner preserves the exact command, input
# hash, stdout/stderr, detailed checker output, exit status and peak child RSS.
R=tenderlink/formal/results/followup-detail-rerun
M=tenderlink/formal/results/followup-detail-membership/detail_refinement_optimized.tla
C=tenderlink/formal/results/followup-detail-constructive/detail_refinement_optimized.tla
sh tenderlink/formal/detail_refinement_check.sh "${R}-pvready" "$M" DRPVReady DRFullPost 420
for action in DRPVTimeout DRPolka DRNilPC; do
  sh tenderlink/formal/detail_refinement_check.sh "${R}-${action}" "$C" "$action" DRFullPost 420
done
# Expected artificial-monitor failure, shell exit12, not a protocol failure:
sh tenderlink/formal/detail_refinement_check.sh "${R}-enabled" "$C" DRNilPC DRNeverStep 90
```

The runner uses Java 25, Apalache 0.62.4, `JVM_ARGS='-Xmx3g -XX:ActiveProcessorCount=2'`,
`TMPDIR=/var/tmp`, the shared memory/performance lock, and a hard bounded timeout
with a ten-second kill grace. It starts no server. Only one heavy verifier runs
at a time. The first successful run's observed JVM RSS snapshot was 5,957,144 KiB,
not merely the heap limit. Source and tool hashes are in
`results/followup-detail-provenance.log`. Historical exact invocations are in
`results/followup-detail-commands.log`; the final scoped file manifest is
`results/followup-detail-SHA256SUMS` (run `sha256sum -c` from repository root).
Raw Java timestamps are host local time (UTC+1); runner boundary timestamps are UTC.
Raw checker output is retained byte-for-byte, including trailing whitespace.
No Rust/full-node test, transport/deployment experiment or physical-storage proof
was performed in this follow-up.
