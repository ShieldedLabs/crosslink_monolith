# Independent review of the unbounded tenderlink agreement proofs

## Verdict and claim boundary

**No critical theorem hole found in the reviewed proofs.** Independent Lean
4.19.0 source builds accepted weighted fixed-height agreement, the durable
semantic-authorization adapters (including node-local batched barriers), and
arbitrary-height authorized-context composition. These establish **conditional
agreement of abstract global histories**, not that Rust, recovery, storage,
cryptography, or the host implements those histories.

The significant modeling issue is a **literal internal-state refinement gap**:
Rust commits a nonnil-PC lock/intent before producing the signature, whereas the
original abstract PC transition adds the lock and semantic PC together. The
new authorization adapter addresses this distinction mathematically: its core
history contains committed authorizations, and actual signatures are a proved
subset. The remaining Rust-to-adapter simulation is **not** discharged by that
wrapper. Equating actual-produced history and concrete locks at every internal
persistence cut is still invalid. This distinction was reported to the
coordinator while the authorization layer was being prepared.

This review used only local source inspection and abstract mathematical fixtures.
No production Rust was changed, no operational counterexample was attempted,
and no deployed peer or external system was contacted.

## Reviewed inputs and independent checks

Source baseline: `822b9ff5099fbb1d406c1559b18614f2a29bee8d`.
The authors' separate worktrees supplied the Lean files. Independent copies were
compiled into a reviewer-owned build directory; author `.olean` files were
neither used nor overwritten. The final reviewed source pins are:

| Reviewed file | SHA-256 |
|---|---|
| `unbounded.lean` | `bcbb9710e7159b8c8748ec58ec4a915fbd6d808875e60571cc53a25fe9fcea0c` |
| `unbounded_protocol.lean` | `2af2dd7895c20b42d8bfdfaed78e9661033ac781dd67ea5ab09aa7db5d409dd7` |
| `unbounded_tests.lean` | `f648ef6e448b0c899499662e26fdf373017d4ad922c1ef88674938af28460aa6` |
| `unbounded_refinement.lean` | `4e077b0fd069ab7b843d75a4922dd2e712ec3a8d370c36370e1de811bd6ee838` |
| `unbounded_refinement_tests.lean` | `9add66f29c0abff1eb35053f22004f935818d313857f7ee40b4e9484a8e14967` |
| `unbounded_local_refinement.lean` | `ed063b85b748796c3f20ccef406db458aca9bcd1687ff04861377050c701cdb6` |
| `unbounded_local_refinement_tests.lean` | `54f71fd72f9eb74a57c9f84ae10f203e1b98d1eef99f191e6bf1da915660ab56` |
| `composition_unbounded.lean` | `abac877ddec605dc8e453f23aa02836c2db32b5a955107023b6152ff8cfbeb73` |
| `composition_unbounded_tests.lean` | `b3f67412259c93d4fae017499822262d0b096bd504a2a4a4f762434371880ee7` |

Toolchain: the supplied official Lean **4.19.0**, release commit
`6caaee842e94`. The final build used **`-t0 -j2`**, reducing macro trust to zero
and limiting threads to two. There was no SMT process, native-decision oracle,
mathlib installation, or trust-raising directive. This does not independently
establish the compiler/toolchain's correctness.

| Check actually executed | Result / retained evidence |
|---|---|
| Compile arithmetic from source | PASS; `results/proof-review-final-unbounded.log` (empty successful output) |
| Compile protocol from independently compiled arithmetic | PASS; `results/proof-review-final-unbounded_protocol.log` |
| Compile author's nonvacuity/boundary tests | PASS; `results/proof-review-final-unbounded_tests.log` |
| Compile authorization adapter and crash-cut witnesses | PASS; `results/proof-review-final-unbounded_refinement{,_tests}.log` |
| Compile node-local batched adapter and witness | PASS; `results/proof-review-final-unbounded_local_refinement{,_tests}.log` |
| Compile unbounded-height composition and witnesses | PASS; `results/proof-review-final-composition_unbounded{,_tests}.log` |
| Compile independent `proof_review.lean` | PASS; `results/proof-review-fixtures.log` |
| Inspect full theorem signatures/constructors | Core, authorization transition/invariant, and chain authorization/behavior signatures printed in fixture log |
| Search reviewed Lean sources for proof bypasses | No `sorry`, `admit`, `unsafe`, custom `axiom`, `native_decide`, foreign implementation, or trust-raising directive found |

An initial final-build invocation with `-M2048` failed before checking a theorem:
this Lean distribution rejected the generated `max_memory` option. That output
is retained in `results/proof-review-option-failure.log` and is not a pass.
Removing only that unsupported memory option yielded a successful source
rebuild. The final fresh-directory rebuild covers all nine author modules and
the independent fixture; its commands, source pins and explicit PASS markers
are retained in `results/proof-review-verification.log`. The final run uses
an OS address-space limit of 4 GiB rather than the unsupported Lean flag.

`#print axioms` for `weighted_agreement`, `agreement`, `lockBarrier`,
`reachable_local`, weighted arithmetic, authorization/signature agreement, and
weighted composition reported only Lean's standard `propext`,
`Classical.choice`, and `Quot.sound`. `LocalInvariant.initial` and `uniquePolka`
reported no axioms; composition's generic `context_unique` uses only `propext`.
The reviewed nonvacuity/fixture theorems also use only standard logical axioms.
The important negative observation is absence of `sorryAx` and of an unproved
protocol-specific axiom; classical choice itself is not a consensus assumption.

## What the main theorem actually quantifies

`unbounded_protocol.lean:361-364` proves:

- Arbitrary `Node` and `Value` types, not a fixed four-node or two-value domain.
- One finite roster **list**, natural-number weight function, and fixed faulty
  predicate, packaged in `Network`.
- `3 * faultyWeight <= totalWeight`, with strict certificates
  `2 * totalWeight < 3 * signerWeight`.
- One state reachable from the specified initial state by a finite sequence of
  the defined correct PV/PC/round/stutter transitions.
- Any two nonnil PC certificates in that state, at arbitrary natural-number
  rounds, have equal values.

There is no finite execution-length or round cap. This covers all finite
prefixes of an infinite execution, hence any pair of certificates that occurs
at finite points on that execution. It is not a termination, fairness, or
infinite-round execution-realizability theorem for machine integers.

The roster permits zero weights, repeated entries, and even zero total. These
are not hidden assumptions: the arithmetic theorem is valid for them. Duplicate
identities have their multiplicity counted consistently in every sum and can be
collapsed into one identity with aggregated weight. Zero-total configurations
cannot form a strict quorum and therefore give a vacuous agreement instance.
Rust rejects empty rosters, zero weights, and duplicate keys. These stronger
configuration restrictions are not missing requirements of the mathematical
intersection lemma; positive, decision-producing witnesses are checked below.

The `Quorums.inter` field quantifies over **all** signer predicates `P,Q`, not
only a chosen decision quorum, current row, or favored honest cohort. It is an
explicit premise of the structural theorem. The weighted theorem discharges it
with `Network.quorum_intersection`, and discharges upward closure with
`Network.quorum_mono` (`unbounded_protocol.lean:354-358`). It does not silently
assume the required weighted overlap.

The non-strict fault bound is sufficient for agreement with strict quorums.
It must not be advertised as correct-only quorum availability: `correct_quorum`
has a separate strict fault premise (`unbounded.lean:126-134`), and the author's
three-equal-weight boundary witness proves no correct-only quorum exists at
exactly one-third faulty weight.

The final arithmetic extension also proves `ThresholdNetwork` intersection from
`total + faulty < 2 * minimum` and quorum weight `>= minimum`; it specializes
tenderlink's strict integer threshold to `minimum = floor(2*total/3)+1`. This is a
sufficient aggregate-weight condition, not a necessary fault bound for every
particular roster with indivisible unequal weights. No progress conclusion or
permission to weaken implementation fault policy follows from this extension.

## Hidden-premise and circularity audit

**No finding: agreement is not a guard.** `Step` has only PV, PC, increasing
round entry, and stutter (`unbounded_protocol.lean:65-75`). Neither uniqueness,
the lock barrier, nor agreement appears in their premises.

**No finding: provenance/causality are derived at the main theorem boundary.**
`LocalInvariant` includes PV/PC signing once, historical-round bounds, PC phase,
PC polka provenance, lock provenance/latestness, and causal escape history. The
last property says a later conflicting PV following a nonnil PC needs an
intervening conflicting polka. It is an assumption of `agreement_of_local`, but
**not an independent assumption of `weighted_agreement`**: initialization and
all transitions establish it, and `reachable_local` supplies it.

In particular, `new_pv_escape` uses the actual PV guard, the current lock's
origin/latestness, and PC phase plus PV freshness to make the witness strictly
older than the new PV round (`unbounded_protocol.lean:133-153`). Merely checking
that a lock exists would not discharge that reasoning. Nonnil PC requires a
same-round polka but does **not** require that the signer's own PV had the same
value; `Step.pc` requires only some PV in that round, as does the old kernel.

`uniquePolka` then follows from honest intersection and PV signing once.
`decisionPolka` extracts an honest PC signer from a decision quorum.
`lockBarrier` uses strong induction on the candidate polka's natural round and
the strictly earlier causal witness, not receipt order or a bounded round set.
`agreement` compares the two certificate rounds and applies the barrier.

**Modeling limitation: initial/recovered states are not arbitrary.** Initial
correct histories are empty, locks absent, and rounds zero. The theorem does
not accept a snapshot merely because its signatures, types, or current locks
look well formed. A mid-height recovery needs a reachable historical witness
under the chosen abstraction, with no authority rollback. Descriptor checks
are supporting implementation evidence, not that historical witness.

**Modeling limitation: fixed correct identities.** Initial histories contain
all possible semantic PVs/PCs of every noncorrect identity at all natural
rounds and values. This allows equivocation, withheld evidence, old evidence,
and arbitrary Byzantine scheduling without a restricted Byzantine transition.
All these signatures are available abstractly from the start. Enlarging that
evidence cannot disable a correct action: freshness/phase concern its own
history, while justification/backing use upward-closed quorums. Correct votes
remain constrained to actual abstract transitions. Identities outside the
weighted roster cannot contribute weight. This does not prove adaptive or
retired-key security unless every identity whose relevant history may become
arbitrary is included in the fixed faulty weight budget.

## Independent mathematical challenges

The reviewer-owned `proof_review.lean` adds the following kernel-checked checks:

1. **Global history growth.** Every `Step` preserves both PV and PC history;
   every finite continuation does too. `different_time_agreement` lifts an
   earlier certificate into the later reachable state and proves agreement
   across different times of the **same execution**. The author's final source
   independently adds `execution_agreement` for a whole step-indexed behavior;
   both versions were checked.
2. **Quantifier negative control.** Two independently reachable singleton
   executions can decide `false` and `true` respectively. This is not a
   counterexample: `agreement` has one shared global state. A Rust bridge must
   put all correct keys' authorizations and both compared certificates into
   one common global execution; separate per-engine reachability is inadequate.
3. **Nonvacuity with Byzantine contribution.** For positive unequal weights
   `[2,1,1,1]`, faulty key 3, correct keys 0 and 1 can decide any value while
   correct key 2 remains silent. The signing correct cohort has weight 3,
   below the strict `>10/3` threshold; the Byzantine signature supplies the
   remaining weight. Every Byzantine PC at every round/value remains present.
   Thus the proof is not accidentally excluding equivocation or relying only
   on the no-fault singleton witness.
4. **Nil lock preservation.** The PC constructor leaves both lock value and
   lock round unchanged for nil, for every node.
5. **Pre-sign cut negative control.** A mathematical state with a justified PV
   and newly installed lock but no PC signature is not literally `Reachable`
   under the original atomic-PC graph: `lock_origin` would require the absent
   PC. This precisely demonstrates the internal-cut mapping issue below; it
   is not a production safety violation.
6. **Actual-signature cross-height link.** `signed_composition_agreement` and
   `local_signed_composition_agreement` instantiate the generic chain theorem
   using materialized PC certificates from the atomic and node-local batched
   authorization adapters, retaining the explicit common-history and
   deterministic-successor contracts.

The author's independently recompiled tests additionally establish decisions
for every natural round and arbitrary value in a positive singleton roster,
and a genuine older conflicting-polka justification in the four-node model.
That justification is permitted at round 2 and rejected as an older
justification at round 1. These witnesses support nonvacuity, not liveness.

## Rust correspondence: exact remaining proof obligations

References below were independently inspected in the reviewed source baseline.
The old Quint kernel has the same signing/phase/lock core, but finite round and
value domains; its proofs do not discharge any Rust obligations in this table.

| Obligation | Source evidence and what is still unproved |
|---|---|
| Common authorized height/configuration/identity interpretation | `engine.rs:124-144` checks positive distinct keys and arithmetic bounds, not authorization. The Lean theorem fixes one `Network`; native/config and chain namespace signing differ at `engine.rs:258-325`. Host agreement on roster, weights, domain, and height remains external. |
| Authenticated global history | `core.rs:9-47,74-99` verifies group kinds, signatures, height, distinct signers and thresholds. A machine proof must show every accepted correct semantic vote was produced under the same key authority, and every row/certificate maps into the shared ghost history. Cryptography, parsing and physical-key uniqueness are not proved by a Prop-valued history. |
| PV guard | `core.rs:644-670` checks validity, exact justification and unlocked/same-lock/older-round conditions. `Header::verify` enforces `valid_round < round` (`engine.rs:388-392`); exact matching verified old polka sets `justified` (`core.rs:354-361`). Their combined invariant, including persisted `justified`/slot identity and local proposal path (`engine.rs:1575-1597`), must imply `mayPV`; no single local boolean proves it alone. |
| PC phase and provenance | `core.rs:672-711` requires Prevote/Precommit phase, valid body and matching current PV quorum; only Prevote acquires a lock and PC intent. `engine.rs:1204-1241` and recovery `core.rs:1024-1041` supply phase/signing-order evidence. Need a proof that every correct authorized nonnil PC has this backing and some same-round authorized PV, including interrupted/recovered paths. |
| Signing once across pruning and all key uses | `engine.rs:1218-1233` checks existing intent; `materialize:1189-1197` reuses matching own content and checkpoints before signing; recovery validates intents/own votes. These are bounded current records, not the global ghost history. Prove monotone rounds, durable choice preservation, exclusive authority, and no out-of-band correct use of public `Vote::sign/try_sign` (`:278-306`). The helpers themselves are not lock managers. |
| Monotone round and stable lock | `core.rs:405-451` jumps strictly above current; `:733-742` checks successor arithmetic; `engine.rs:1409-1455` changes round and clears rows/intents without resetting lock. Need all entry/recovery paths to preserve the semantic authority; failed/exhausted operations must not enable a later contradictory signer invocation. |
| Decision inclusion | `core.rs:249-267` accepts matching verified any-round DEC; `:595-615` constructs current-row PC certificates. Need every actually exposed decision certificate's signer predicate included in the common history. `:585-592` additionally checks Valid before application decision; external validity is not proved by agreement. |
| Retained versus historical evidence | `core.rs:280-307` can replace current Byzantine columns; `engine.rs:1101-1107` clears volatile rows. Ghost history must retain **all** past semantic votes/authorizations regardless. A retained-row snapshot is not the Lean history and old DEC comparison cannot use it as one. |
| Cross-height composition | `composition.qnt` intentionally abstracts one certificate round per context and two heights; it is not a Lean/Rust simulation. The new `composition_unbounded.lean` links the abstract weighted theorem across arbitrary heights, but retains authorized adoption, unique deterministic successor context and common per-context histories. Host reconstruction, child-body validity, retirement and historical key trust remain unproved implementation obligations. |
| Machine integer/encoding correspondence | Lean uses `Nat`, `Option Value`, and exact sums. `Config::build` checks total arithmetic; `Config::quorum` checks `w <= total` and strict threshold; round guards fail closed. Proving all counters, content IDs, tags and encodings preserve those meanings is separate from an unbounded mathematical theorem. |

### Internal PC intent / durable-commit boundary

`core.rs:688-710` installs lock, current VC, phase and PC intent, calls
`commit(d)`, and then calls `materialize`. `materialize` checkpoints the whole
image before invoking the signer (`engine.rs:1193-1197`). The safety-required
ordering therefore deliberately admits a committed lock/intent whose signature
has not been produced yet.

Moreover `commit(d)` is only `write_descriptor` (`engine.rs:1002-1004`). Buffered
`DurableStore::update_metadata` stages changes and flushes immediately only in
eager mode (`durable.rs:236-245`); successful `flush` performs atomic backend
replacement (`:284-318`). A buffered working image is not the recovery image.
Thus neither every `commit(d)` call nor every in-memory descriptor update is
a durable authorization event.

A correct bridge needs a distinct **committed semantic authorization history**
(or another explicit weak simulation): include a PC at its irrevocable
lock/intent linearization point, prove actual correct signatures are a subset
of that history, map volatile preparation to stutter, and restore the committed
projection after crash. It must retain prior authorizations in ghost history
even after the bounded implementation discards their records. If one durable
replacement publishes multiple changes, the bridge needs a permitted finite
abstract continuation, not an unexplained single `Step` assumption.

The critical remaining work is to derive that common global authorization run
and its guards from Rust/storage execution, not merely put `Step` or `Reachable`
into the definition of a supposedly concrete checkpoint transition. A
conditional interface lemma is valuable but is not itself this derivation.

## Authorization adapter: useful theorem, not a Rust derivation

The reviewed `unbounded_refinement.lean` makes the state distinction explicit.
`Machine.durable` is a core `State` interpreted as committed authorizations;
`staged` is speculative; `signedPV/PC` and `publishedPV/PC` are separate ghost
histories. Stage and crash preserve the durable projection. Materialization
requires a committed semantic authorization, and publication requires the
signature. The invariant proves:

1. the durable authorization projection is core-reachable;
2. signed histories are subsets of authorization history;
3. published histories are subsets of signed history.

The inclusion proof is substantive: commit preserves old authorizations by
history monotonicity; each newly materialized/published tuple has the required
prior membership. `signed_agreement` and `published_agreement` then transfer
certificates through quorum monotonicity and apply the core theorem. Byzantine
materialization is not accidentally prohibited: all noncorrect authorizations
already exist in the initial core history. Speculation can be arbitrary but
cannot license a signature.

The crash-cut test proves a **reachable committed lock/PC authorization with no
PC signature yet**, then crash, materialization, publication and an actual
certificate. A separate test discards speculative lock preparation. Both
independently compile. This addresses the representational objection to literal
produced-PC `lock_origin`; it does not prove an implementation simulation.

The reviewed adapter's `Transition.commit` explicitly requires
`valid : Step Q M.durable candidate`, and materialization explicitly requires
membership in `M.durable`. Therefore it **assumes the local kernel transition
contract at the interface**, rather than deriving it from a Rust descriptor,
callback, disk replacement, or signer call. This is a properly labeled
conditional adapter, not circular agreement reasoning and not a completed
Rust proof. Its global `durable` record is ghost state, not an assertion that a
whole distributed system is atomically checkpointed on one disk. A concrete
bridge still needs compatible per-key linearization, committed-image selection,
all guard/provenance obligations above, and suitable finite continuation for
any batched publication. Current physical intents alone cannot reconstruct old
committed authorizations after round/height pruning.

### Node-local batched barriers

The later `unbounded_local_refinement.lean` removes the adapter's single-stage,
single-step restriction without assuming an atomic physical global checkpoint:

- `OwnedStep` uses the original PV/PC/round guards but fixes the acting key;
  `OwnedStep.kernel` explicitly embeds each such event in the original `Step`.
- `Path` is the finite same-key closure of those events, not an arbitrary
  reachable replacement. `Path.reachable`, `.pv_mono` and `.pc_mono` preserve
  the common run and its old authorizations.
- Workspaces are indexed by owner. `barrier_frame` proves a successful barrier
  leaves every other key's PVs, PCs, rounds, locks and staged workspace unchanged.
- `invariant` and `published_agreement` follow from the continuation and subset
  arguments; the nonvacuity witness publishes a certificate at any Nat round.

These are meaningful frame and abstraction lemmas, not a proof that a concrete
barrier satisfies them. `Transition.barrier` still takes the exact premise
`Path Q owner M.view.durable (replace M.view.durable candidate owner)`. The
implementation must construct it from the successfully persisted node image,
including every intermediate local semantic choice and its supporting evidence
in the current common history. A buffered `commit(d)` is insufficient. Lost or
pruned intent fields cannot erase old ghost authorizations; an unsuccessful
checkpoint cannot license materialization. Whether concurrent, node-local
concrete executions admit this one compatible global history remains a source
simulation obligation. The wrapper's guards may use authorized rather than
already materialized polkas; this is an explicit safety overapproximation, not
a claim that its nonvacuity witness is a literal Rust schedule.

No new theorem hole was found in this layer. The explicit finite-continuation
premise improves the refinement interface while keeping its unproved concrete
part visible.

## Arbitrary-height composition review

`composition_unbounded.lean:28-31` defines authorization solely from a common
initial context and a predecessor's genuine context-scoped certificate.
`System.context_unique` (`:40-59`) is actual induction over arbitrary `Nat`
height: equal predecessor contexts plus local certificate agreement yield equal
certified values, hence equal deterministic successors. Neither unique context
nor global agreement is an adoption guard.

The generic theorem's local-agreement premise is explicit, not hidden.
`weighted_local_agreement` (`:106-117`) discharges it with the fixed-height
weighted theorem. It requires one **common cumulative reachable history** for
each authorized `(height, context)`, encompassing all keys and compared
evidence. A merely typed history, per-receiver history, or independent history
chosen for each certificate is insufficient. `weighted_behavior_agreement`
(`:146-162`) instead takes one initialized, step-by-step trace per authorized
context and invokes `execution_agreement` at the two observation times.
There is no finite height bound or adjacent-roster-overlap premise.

Nonvacuity is not inferred from the abstract induction: the composition tests
construct real PV and backed-PC transitions at every natural height, accepted
certificates at every height, and pairwise disjoint physical rosters `[h]`.
These all independently compile. They are an infinite family of finite
reachable witnesses, not a claim of real-time chain progress.

The remaining contracts are strong and consequential:

- `initial` is one agreed trusted checkpoint, not a peer-chosen bootstrap.
- `successor` is one common deterministic function of the exact predecessor
  context and value; context includes the relevant parent/configuration/ID
  interpretation. Rust/host reconstruction must actually realize it.
- `Accepted` means `Authorized ∧ certificate`. It is **not** a sound-ledger-validity
  predicate. `parent_binding` additionally assumes the exact successor parent
  projection; it does not derive validity of each certified child's body.
- The abstract authorization relation establishes ancestry, not a runtime
  proof that a receiver verified the predecessor before starting the child.
  Admission, retirement and enduring key trust remain implementation contracts.

Finally the reviewer fixture directly links the new abstractions:
`signed_composition_agreement` defines chain certificates from **actual
`Machine.signedPC`**, then discharges generic chain local agreement with
`Machine.signed_agreement`. `local_signed_composition_agreement` does the same
for the node-local batched adapter using `Local.invariant`, signed-history
inclusion and the core agreement theorem. Both retain one common reachable
machine per authorized context and the same deterministic adoption contract.
These checked corollaries avoid treating a pre-sign authorization quorum as an
actually materialized certificate. They do not remove any Rust obligations.

## Reproduction

From repository root, use the supplied toolchain and author source directories
below, or set `A=C=F` after integration. Outputs stay in a new local directory;
no source-tree `.olean` is used or overwritten. The source pin table above
identifies the reviewed revision, not whichever later revision happens to exist.

```sh
set -eu
ulimit -v 4194304
F="$PWD/tenderlink/formal"
A=/var/tmp/d28-unbounded-20261129/tenderlink/formal
C=/var/tmp/d28-composition-20261129/tenderlink/formal
L="$A/results/unbounded-toolchain/lean-4.19.0-linux/bin/lean"
B=$(mktemp -d "$F/results/proof-review-recheck.XXXXXX")
export LEAN_PATH="$B"
trap 'rm -f "$B/unbounded.olean" "$B/unbounded_protocol.olean" \
  "$B/unbounded_tests.olean" "$B/unbounded_refinement.olean" \
  "$B/unbounded_refinement_tests.olean" "$B/unbounded_local_refinement.olean" \
  "$B/unbounded_local_refinement_tests.olean" "$B/composition_unbounded.olean" \
  "$B/composition_unbounded_tests.olean"; rmdir "$B"' EXIT
for module in unbounded unbounded_protocol unbounded_tests \
  unbounded_refinement unbounded_refinement_tests \
  unbounded_local_refinement unbounded_local_refinement_tests; do
  flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock \
    timeout 600 "$L" -t0 -j2 --root="$A" -o "$B/$module.olean" "$A/$module.lean"
done
for module in composition_unbounded composition_unbounded_tests; do
  flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock \
    timeout 600 "$L" -t0 -j2 --root="$C" -o "$B/$module.olean" "$C/$module.lean"
done
flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock \
  timeout 600 "$L" -t0 -j2 --root="$F" "$F/proof_review.lean"
```

## Classification and limits

- **Critical theorem hole:** none found in the reviewed core, conditional
  authorization adapters, or arbitrary-height composition theorems.
- **Modeling limitation:** no machine-checked Rust/storage/crypto/host refinement;
  pre-sign PC cuts specifically refute a literal produced-history/lock map.
- **Proof improvement, checked here:** explicit monotone-history and
  different-time agreement, Byzantine weighted nonvacuity, and actual-signature
  adapter-to-chain corollaries for atomic and node-local batched barriers.
- **No finding:** hidden agreement guard, circular causal invariant, bounded
  natural-round quantification, restrictive same-value-own-PV PC rule, or
  custom axiom/oracle in the reviewed theorem dependencies.

No Rust build or test suite, new Quint model checking, physical power-loss test,
whole-node run, application-validity proof, or liveness proof was performed by
this reviewer. Previously reported finite-model and Rust-suite results were not
recounted as independent checks.
