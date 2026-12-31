# Independent unbounded-durability and signing-order review

**Verdict: no proof or harness defect found in the pinned scope.** Fresh Lean
checks and all six independent Kani harnesses passed. The proofs remain conditional
and separate; this review does not promote them to whole-engine refinement or
physical durability. The main qualifications are the height-scoped meaning of
lock coverage, round-retirement fence dependence, explicit public-call adapter,
and bounded structural Rust scope.

Review inputs are frozen at `931602e32da9e4738a47bbf8e5b6e8c50c4f62d2`
(durability) and `8e1e0f584ec7e2368f1087977e8b3b3566e5acf9`
(signing order). The reviewer starts at
`5d47483bcbad2025930370bc17e964a07404bad1`; `BOUNDARY_REVIEW.md`, its artifacts,
and all earlier proof reviews remain unchanged. Only this report,
`durable_review.lean`, and `results/durable-review*` belong to this follow-up.

## Scope and interpretation

The two packages establish different conditional results. They do not compose
into a checked Rust-to-Lean simulation merely by being checked together:

- Lean: one signer's two-slot current image over arbitrary natural heights/rounds,
  arbitrary value type, and arbitrary finite histories/infinite observation indices.
- Kani: unchanged local Rust bodies with full-width integer/ID inputs but three
  fixed slots, reduced descriptor/storage/signing interfaces, and at most one vote
  operation followed by one continuation.

Neither proves quorum/polka correctness, the whole caller graph, recovery
provenance, physical storage, cryptography, host configuration uniqueness, STP,
liveness, or deployment ownership. No production change or vulnerability
reproduction is part of this review.

## 1. Lean operational and induction audit

References in this section are to the pinned `durability_unbounded.lean`.

### The result is not assumed by the transition relation

`Step` (111–126) refers only to the two images and operational slot/frontier/lock
conditions. No `Invariant`, `Safety`, `NoEquivocation`, ghost authority membership,
or ghost signature membership is a premise. Checkpoint is unguarded; its new
historical authorities are exactly the current working intents (96–97).
`ReadyToRetire` (109) compares current intents with the durable image, not with
history. The review's `ready_iff_slots` expands its quantification into explicit
per-slot equality. When both slots are empty the condition is vacuous and permits
strict jumps even without equal working/durable frontiers.

`initial_invariant`, `invariant_step`, and `reachable_invariant` provide genuine
base/preservation induction. The strengthening includes historical uniqueness;
that is an induction hypothesis, not an action guard. In checkpoint preservation
(300–322), uniqueness follows from earlier authority's relation to the current
frontier and immutable per-kind intents. Same-key current records cannot differ;
strictly older records cannot equal a new current key. Sign uses durable current
intent authorization; publish uses a durable own record's established signature
provenance. Crashes copy the latest complete saved image.

That crash rule assumes acknowledged whole-image replacement never rolls back;
it is not an atomicity/anti-rollback implementation. There is no explicit failed-
write result or active/poisoned flag in Lean. Reducing uncertain old/new errors to
pre-/post-checkpoint crashes requires external fail-stop/reopen behavior. Honest
load, complete referenced-byte consistency, exclusive identity ownership and
stable signing context are also outside this theorem.

`Authorized` (60) permits all *older* records as a relation to an image. This is
not an oracle admitting a new signature: no transition uses that permissive
predicate as permission to sign. Actual new signatures still require the current
intent, same durable frontier, and matching durable intent. Similarly, append-only
ghost predicates are histories of actual model actions, not executable retained
storage or quorum evidence.

### Domain and semantic boundaries

Heights and rounds are genuinely `Nat`; `roundJump`/`heightJump` admit any strictly
larger target, not just successor values. `V : Type u` has no finite-domain,
inhabitance, or decidable-equality premise. Inner `Option V` distinguishes nil;
outer `Option` distinguishes an absent slot. The image has exactly two kinds,
two current own bits, and one lock. ENTER and proposal/header signing are omitted.

`Covers` (64–66) is conditional on a nonnil PC at the image's **current height**.
A covering lock at a strictly later round can have a different value. `MayPrepare`
(83–84) permits that relock without requiring a polka. Therefore lock coverage is
neither permanent same-value locking nor consensus agreement. Height retirement
legitimately clears the old lock; old signatures remain historical, not covered
by a current-height lock requirement.

`Own` means the current intent plus its materialization bit. It contains no
signature bytes or key validation. Same semantic content may be materialized
again after crash. Signature history is a set of semantic records, not an event
count or a deterministic-signature-bytes claim. Publication additionally requires
that own record in both images; a second checkpoint after signing can establish it.

### The retirement fence's exact significance

The fence is consequential for **round retirement of a prepared nonnil PC**:
`round_image` (388–403) needs it to convert the pending lock's current-intent
origin into durable historical authority before clearing that intent. The author's
unfenced expression loses origin with no signatures; the review separately proves
that expression unreachable under `Step`. This is a toy-model control, not a Rust
bug or exploit.

Do not strengthen this into “every fence conjunct is needed for every safety
claim.” `height_invariant` (438–456) does not consume readiness because height
retirement also removes the lock. `sign_invariant` (343–361) does not use the
separate working/durable lock-equality guard, and publication preservation only
needs the durable own premise. These are genuine operational restrictions of the
specified machine; the proof simply supports some weaker transitions too. They
are not hidden assumed conclusions. This is a rule-minimization observation only:
all certified reachability/path theorems here still use the unchanged `Step` and
therefore retain its actual hypotheses.

Durable frontiers are monotone along arbitrary continuations, whereas volatile
retirement may be lost on crash. The independent fixture reaches a real signature,
jumps working round directly from 0 to 7 without a second checkpoint, then crashes
back to round 0. The own bit is lost, but its semantic signature and durable intent
authority survive. This is consistent with semantic re-signing and with the
qualified `retired_never_current` theorem, which requires **durable** retirement.

### Independent corollaries and nonvacuity

`durable_review.lean` adds:

1. The slot-only retirement-fence equivalence and empty-slot jump permissiveness.
2. History monotonicity for arbitrary paths, and equality between any earlier
   published choice and a later same-key signature; future durable lock coverage
   for that earlier publication, with the same explicit height qualification.
3. An actual signed **and published** record at every natural height/round, for
   either kind and every `Option V` value. Nil works even when `V` is empty.
4. The signed volatile-retirement rollback witness described above.
5. Unreachability of the author's deliberately unfenced lock-origin expression.

These sharpen the scope without replacing the author's guards or proving a
stronger production claim. Author witnesses also cover prepared crashes, durable
lock before signature, semantic re-signing, nil preserving an old lock, competing
later relocks, slot retirement, and publication.

## 2. Rust extraction and harness audit

The unchanged extractor's three tests passed in a private mirror. Regenerated Rust
and JSON are byte-identical to the author's frozen files. Independently checked
**14 complete source ranges**, without calling the extractor's brace scanner:

`engine.rs:82–90,235–239,240–244,246–252,505–511,975–983,986–992,995–1001,`
`1002–1004,1008–1013,1144–1147,1148–1150,1173–1203,1204–1243`.

These cover all five requested type/impl items and all nine method bodies. The
source in the review worktree is byte-identical too. The brace scanner is still
not a general Rust lexer; pinned exact-source agreement does not verify arbitrary
future extraction. The generated wrapper, standard library model, Kani compiler,
CBMC/solver and machine execution remain trusted.

### Premises are not outcomes

The only `kani::assume` uses restrict finite fault selectors (`<=2`, `<8`, `<6`).
No assumption asserts successful signing, a successful fence, an expected error,
intent immutability, or non-equivocation. Branch-dependent assertions are paired
with unconditional success and error-stage witnesses.

`Vote::try_sign` counts invocation **before** checking signer failure and asserts
six obligations: a full fence after every tracked write, fence before invocation,
complete reduced descriptor equality, exact durable intent, current frontier,
and correct validator. The mock's successful `flush` supplies atomic full-image
persistence by implementation; that is the storage-interface premise, not an
independent physical storage proof. Publication flush never credits the audit's
full signing-fence timestamp.

The opaque lock and evidence token are copied and compared without interpreting
their validity or body/certificate dependencies. `insert_own` only counts a call;
`emit_vote` publication-fences and counts rather than executing production sink
code. Actual OWN provenance, signature bytes, cryptographic success, row mutation,
transport, reentrancy and emission policy are not established.

The mock permits old/new uncertain outcomes, including a failed descriptor write
or OWN write, and full/publication flush failures. The exact failure-stage witness
asserts the durable descriptor's old/new result for the first descriptor-write and
full-flush failures. It does **not** assert an old/new physical whole-image result
for every possible backend operation. In particular descriptor and OWN are separate
mock cells; no real atomicity theorem follows from their assignments.

### Exact per-harness interpretation

| Harness | What is checked / necessary qualification |
|---|---|
| `materialize_arbitrary_intent_own_and_failures` | Arbitrary selected intent and OWN content; observer exclusion; invalid current intent and mismatching current OWN rejection; no descriptor/lock replacement; exact invocation/signature accounting. A matching preexisting OWN is trusted prior evidence, not a newly proved historical signature. |
| `vote_immutable_existing_intent_and_nil_lock` | Existing selected intent cannot be overwritten; same requested ID returns without revalidating an existing intent; other ID rejects; lock and frontier unchanged; exact newly invoked content. This is not the nonnil-PC lock-acquisition rule. |
| `failure_retires_and_blocks_continuation` | Fresh validator intent in Propose; terminal result implies adapter deactivation, and one subsequent adapter call returns Inactive without more signing or durable-descriptor mutation. Only Storage faults are generated on this fresh valid path; the broader Corrupt/Exhausted disjunction does not demonstrate those errors arise here. |
| `checkpoint_and_finish_error_classification` | Both extracted barrier methods classify symbolic success/failure and initial activity; direct `finish` tests success plus all seven Error variants. No actual exhausted-round execution is proved by selecting `Error::Exhausted`. Descriptor absence/Stale from `check` is outside the mock, whose descriptor is always present. |
| `reachable_new_signature_and_preexisting_replay` | No-failure fresh vote necessarily invokes/signs/publishes once, then matching OWN replays without another signature. Actual replay success is nonvacuous. |
| `reachable_failures_old_or_new_durable_image` | Six fault stages necessarily reach specified errors and exact call/success counts; old/new choice symbolic; signer Invalid is nonterminal with one invocation and zero successful signatures. No outcome is assumed. |

An absent selected intent returns successfully from `materialize` before checking
any supplied OWN record. Thus “mismatching current OWN is rejected” means a
mismatch against an existing, otherwise valid current intent; it is not a general
OWN-validation theorem. Existing same-ID intents similarly bypass revalidation in
`vote` (as the author report already notes).

The complete methods are extracted, but the terminal continuation theorem belongs
to an **explicit check → private call → finish adapter**, not a complete extracted
public operation. Private `materialize`/`vote` do not themselves guarantee that
whole discipline. `finish` deactivates only Storage/Corrupt/Exhausted and never
reactivates; Invalid does not deactivate. Proving every real call site obeys the
adapter remains a separate obligation.

Three slots are fixed; only one selected intent/OWN slot is initially populated.
Height/round, all requested/initial IDs, signer indices, lock and evidence fields
range over their stated production widths. The validator domain is any `u32`
index plus an observer sentinel, not a real roster membership proof. Full-width
values do not turn the bounded operation sequence into arbitrary-execution
Rust non-equivocation.

### Why these two packages do not yet close the refinement bridge

Lean's nonnil PC preparation updates lock and intent together. The extracted
private Rust `vote` preserves the opaque lock for all inputs. The real nonnil-PC
path updates VC, lock and intent in `core.rs:688–710` then calls `materialize`;
that preparation/evidence path is outside signing-order's extraction. The prior
arithmetic PC-branch proof uses separate semantic shims. Combining these local
facts still requires checked correspondence for guard evidence, complete descriptor
and body regions, call ordering, and all error/retirement/recovery interleavings.

The Lean retirement fence is not a literal generic `ReadyToRetire` check in Rust
`start` (`engine.rs:1409–1453`). It models the synchronous preparation/fence ordering
of actual callers. `start`, monotone-round admission, initialization, proposal
signing, recovery reconstruction and the full public-caller graph are not covered
by this signing-order package. The read-only source comparisons here are not a
machine-checked simulation.

## 3. Observed independent results — 2026-11-29

| Check | Observed result |
|---|---|
| Frozen inputs | Nine source/template/document/generated/provenance inputs match the specified immutable commits and author worktrees, rechecked after verification. |
| Extraction | **3/3 PASS**; regenerated Rust and JSON byte-identical; all **14 exact source ranges PASS**. |
| Kani 0.68.0 / CBMC 6.11.0 | **6/6 harnesses PASS**, default checking categories, one harness worker, every harness annotated unwind 33. |
| All translated Kani properties | **4,297 checks: 4,295 Success, 2 Unreachable**, no failed/undetermined/error checks. |
| Explicit Rust `assert!` sites | **42 distinct sites, 66 per-harness instances, all Success**. This includes **30 signer assertion instances** (six assertions in each of five signing harnesses). The audit independently matches all literal `assert!` source lines to the reported sites. |
| Fresh Lean author module | **PASS**, Lean 4.19.0 `-t0 -j2`; compiled from pinned source, never from an author's olean. |
| Coherent Lean rebuild with independent fixture | **PASS** in a new import directory; all eight review theorems kernel-checked. |
| Axiom closures | All 19 author reports plus all eight review reports use only `propext`, `Classical.choice`, `Quot.sound`, or subsets. No proof-bypass token found. |

Exact per-harness property counts:

| Harness | Success | Unreachable | Explicit `assert!` instances |
|---|---:|---:|---:|
| `materialize_arbitrary_intent_own_and_failures` | 746 | 0 | 14 |
| `vote_immutable_existing_intent_and_nil_lock` | 862 | 0 | 14 |
| `failure_retires_and_blocks_continuation` | 833 | 0 | 11 |
| `checkpoint_and_finish_error_classification` | 254 | 0 | 5 |
| `reachable_new_signature_and_preexisting_replay` | 769 | 1 | 10 |
| `reachable_failures_old_or_new_durable_image` | 831 | 1 | 12 |

The two Unreachable checks are **implicit Rust safety checks**, not semantic
assertions: generated line 161's array bound in the disabled OWN-failure branch
of the success fixture, and line 292's publication-counter overflow check in the
all-failure fixture. The general harnesses have no unreachable property. The
counter increment is reached and checked in the success fixture; the OWN-error
branch is covered in the symbolic/error fixtures.

No explicit residual `unwind` property appears in this run's JSON or regular
output. Consequently the result is a successful default-check run at the stated
annotations, **not a claim of a positive number of separately reported unwinding
assertions**. There is no disabled unwinding/overflow/memory checking flag. All
five translated unsupported-construct checks report Success. Compiler unstable-
feature and elided-lifetime warnings remain in the complete log.

All compiler/prover invocations used
`flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock`, command timeouts
at most 600 seconds, and a 4-GiB virtual-address-space cap. Lean used at most two
workers, Kani one harness worker; proof runs did not overlap within this review.
No installation, global configuration change, performance measurement, production
edit, key/node/database/network access, exploit reproduction, full Rust suite, or
repeat of the prior 13-harness review was performed.

### Evidence and honest failure accounting

- `results/durable-review-extraction.log` and `durable-review-input-pins.json`:
  frozen commits/hashes, unchanged tests, regenerated-file and exact-range checks.
- `results/durable-review-kani.log` / `.json`: complete independent output and all
  translated checks, including warnings, exact command, versions and executable /
  release-archive pins.
- `results/durable-review-kani-audit-verified.log`: final successful per-property,
  explicit-site and annotation audit; reproducible with `durable-review-audit.py`.
- `results/durable-review-verification-final.log`: coherent fresh-source author
  and reviewer build, final axiom closures, Lean executable/shared-library/top-level
  standard-module pins, and all nine unchanged-input rechecks.
- `results/durable-review-lean-initial.log`: separate successful author-source build.
- `results/durable-review-verification.log`, `durable-review-fixture-retry1.log`,
  and `durable-review-fixture-retry2.log`: **failed reviewer-fixture elaborations**.
  The three errors were rewriting an opaque predicate without projecting it,
  missing local-record unfolding, and `decide` with an unreduced free variable.
  They were repaired without changing any statement or author source; retry 3
  passed, followed by the fresh coherent final build. `sorryAx` in those failed
  diagnostics is not present in the final closure and is not a passed proof.
- `results/durable-review-kani-audit.log` and `durable-review-kani-audit-final.log`:
  **failed reviewer postprocessors**, not Kani failures. The first assigned the
  author's parallel-output counts to the wrong names; the second initially treated
  implicit bounds/overflow checks as explicit `assert!` sites. The retained
  complete/verified audits correct both classifications and check every property.
- `results/durable-review-sha256.txt`: pins only this follow-up's new files, separate
  from every shared/prior manifest. Private compiler scratch is not retained.

### Reproduce without using author build artifacts

From the reviewer worktree root, the preparation helper refuses an existing
`results/durable-review-work` and exports only the pinned Git objects into a new
private mirror. It verifies the author paths still have those same bytes.

```sh
python3 tenderlink/formal/results/durable-review-prepare.py

timeout 600 flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock \
  sh tenderlink/formal/results/durable-review-verify.sh
```

For Kani, enter the following environment **inside** the same lock and a
`timeout 600` shell, sequentially with the Lean command, using new log destinations:

```sh
ulimit -v 4194304
TC=/var/tmp/d28-rust-arithmetic-20261129/tenderlink/formal/results/machine-arithmetic-toolchain
WORK="$PWD/tenderlink/formal/results/durable-review-work"
export RUSTUP_HOME="$TC/rustup" CARGO_HOME="$WORK/cargo-home" TMPDIR="$WORK/tmp"
mkdir -p "$CARGO_HOME" "$TMPDIR"
export LD_LIBRARY_PATH="$TC/rustup/toolchains/nightly-2026-08-21-x86_64-unknown-linux-gnu/lib"
export PATH="$TC/kani-0.68.0/bin:$PATH" RAYON_NUM_THREADS=2
unset RUSTFLAGS KANIFLAGS CARGO_ENCODED_RUSTFLAGS
kani-driver "$WORK/tenderlink/formal/results/signing-order-generated.rs" \
  --output-format regular -j 1 -Z unstable-options --harness-timeout 240s \
  --export-json "$PWD/tenderlink/formal/results/durable-review-kani.json"
python3 tenderlink/formal/results/durable-review-audit.py
```

The documented fixed evidence names describe this retained run; preserve them and
select new output names when repeating it. Source/tool pins establish provenance,
not trust in a compiler bootstrap, physical storage, or the full implementation.
