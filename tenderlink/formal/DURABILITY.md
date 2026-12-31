# Tenderlink durable signing authority: abstract Quint model

`durability.qnt` is a small, finite, standalone Quint 0.35.0 model of the
discipline tenderlink uses so that one honest signer can crash at any point without
equivocating or losing a lock. It is an abstraction *above* storage and STP. It
says nothing about transport, quorums, gossip, Tendermint agreement, or the
bytes/codec/file behaviour of `AtomicBlockStore`.

## What is modelled

One signer, state split into:

* `vol` — the volatile working image (`Engine` RAM / buffered workspace);
* `dur` — the last atomically committed **complete** image. A `Checkpoint`
  replaces it whole with `vol` (old-or-new, never mixed). This is the
  *assumed* contract of `AtomicBlockStore::replace_regions` /
  `DurableStore::open_buffered` barriers (PROOF.md, "Persistence and memory
  are separate contracts"); it is assumed, not proved here.
* ghosts `signed` (every signature ever produced, survives crashes) and
  `published` (every emitted record).

An image holds the current `(h, r)`, a **bounded** per-kind current intent
(`intent: kind -> value | -1`, only for the current `(h, r)`), the precommit
lock `(lr, lv)`, and own signed records of the current `(h, r)`. History lives
only in the ghosts, as in tenderlink (no WAL, no intent history).

Actions and their tenderlink counterparts (tenderlink/src/engine.rs):

| Quint          | Tenderlink                                                                  |
|----------------|----------------------------------------------------------------------|
| `SetIntent`    | `vote()`: writes `d.intents[k]` once; an existing intent with a different id is `Corrupt`. A nonnil precommit sets the lock in the same descriptor. |
| `Checkpoint`   | `commit`/`checkpoint()` (atomic image replacement)                    |
| `Sign`         | `materialize()`: `self.checkpoint()?` precedes `Vote::try_sign`; precondition = durable image already holds the same `(h, r)`, intent and lock |
| `Publish`      | publication barrier before callbacks/emission                         |
| `NextRound`/`NextHeight` | `start()` round/height entry: clears intents, (height) clears lock |
| `Crash`        | process death + recovery (`core.rs`/`recovery.rs` reload, `validate_descriptor`): `vol := dur`, volatile state lost |

Re-signing after a crash is allowed and has identical semantics: the durable
intent is unchanged, so the new signature is the same `(h, r, k, v)` (ghost set
semantics; signature bytes are not modelled).

Kinds: `0` = one generic signed vote kind (stands for ENTER/PREVOTE), `1` =
PRECOMMIT with lock. Proposals are not modelled separately; the proposal
intent/body-before-sign path follows the same write-before-sign pattern but is
not checked here. Lock relock is abstracted: a nonnil precommit may choose a
different value only at a round strictly above the lock round (polka
justification is not modelled).

## Properties (`Safety` = conjunction)

* `NoEquivocation` — no two signatures with equal `(h, r, k)` and different value.
* `SignedDurablyAuthorized` — every signature is either retired by the durable
  image (strictly lower `(h, r)`) or equals the durable current intent.
* `PublishedSigned`, `PublishedDurablyAuthorized` — same for emitted records.
* `LockPreserved` — every nonnil precommit signed at the durable height is
  covered by a durable lock at that or a later round (same value at that round).
* `NoRevival` — no signature lies above the working or the durable `(h, r)`;
  since `Sign` uses the working `(h, r)`, recovery cannot reopen a retired slot.
* `DurableNotAhead` — durable `(h, r)` ≤ working `(h, r)`.

### Inductive strengthening (second investigation)

`Inductive` adds full finite typing, `VolExtendsDur`, `OwnMatchesIntent`,
`intentLocks` for **both** images, and `WorkingAuthority` to `Safety`.
`WorkingAuthority` requires every historical signature to remain authorized by
RAM as well as disk and every historical nonnil PC at the working height to be
covered by the working lock. These are assertions, never action guards. The
original `init`, `step` and all positive/negative transition rules are unchanged.

The missing links in a direct induction over `Safety` are important: checkpoint
copies RAM to disk, so RAM must cover old signatures; publication selects an own
record, so own records must originate in `signed`; signing a PC needs intent and
lock consistency before a signature exists. For a signature in the current
slot, RAM authorization forces its value to equal the immutable current intent;
for a retired signature, monotone image frontiers prevent reopening its slot.
Those facts establish preservation without a guard that assumes no-equivocation.

The initializer for arbitrary induction states uses a compact `ImageDomain`:
only two Boolean selections (one per kind) determine current own records from
the current intents. It does **not** enumerate a powerset of all historical
signatures inside each image. The ghost signature universe still contains all
24 semantic signatures (two heights × two rounds × two kinds × three values),
with arbitrary subsets for the induction pre-state. This is an encoding of the
bounded current-image shape, not extra executable history or an assumption that
only one nonnil value can ever be signed.

Six added deterministic tests reach both competing nonnil precommits across a
relock, a nil PC retaining the old lock, and distinct signatures at retired
round/height keys; they reject changing a committed intent and publishing before
the own-record barrier. Retired emitted records stay in the hostile environment's
`published` ghost, but cannot be republished as a current own record.

## Bounds

`MAX_H = 1`, `MAX_R = 1` (heights 0..1, rounds 0..1), two kinds; values `0..NV`
with nil = 0. `durability_ok` uses `NV = 2`, `durability_ok_nv1` uses `NV = 1`.
These Quint checks alone do not cover unbounded heights/rounds, multiple
signers or arbitrary value domains. The independent Lean result below removes
the height/round/value enumeration bounds for the one-signer operational
current-image abstraction; it does not change these finite results.

## Negative controls (toy bugs, in the model only)

* `durability_nowbs` (`SKIP_WRITE_BEFORE_SIGN`): sign from the volatile intent.
* `durability_rollback` (`ALLOW_ROLLBACK`): recovery may load the previous image.
* `durability_splitlock` (`SPLIT_LOCK_WRITE`): precommit intent and lock in
  separate commits.

These modify only the abstract model; nothing exercises the real implementation.

## Commands and results

Environment (command-local only; system default Java untouched):

```sh
cd tenderlink/formal
export TMPDIR=/var/tmp JAVA_HOME=/usr/lib/jvm/java-25-openjdk \
       PATH=/usr/lib/jvm/java-25-openjdk/bin:$PATH
Q=/home/sam/dev/crosslink_monolith/tenderlink/formal/node_modules/.bin/quint
$Q typecheck durability.qnt
for m in durability_ok durability_nowbs durability_rollback durability_splitlock; do
  $Q test --main=$m durability.qnt; done
$Q verify --backend=tlc --main=durability_ok_nv1 --invariant=Safety durability.qnt
$Q verify --backend=tlc --main=durability_ok     --invariant=Safety durability.qnt
```

Baseline observations on 2026-11-29 at `8e27c651f` (quint 0.35.0,
Apalache 0.62.4 distribution's TLC, OpenJDK 25; retained, not rerun here):

* `typecheck`: ok.
* `quint test` (deterministic witness runs, not proofs): `durability_ok` 6
  passing (`resignAfterCrashTest`, `noSignBeforeCheckpointTest`,
  `forgetUnsignedIntentTest`, `noRollbackTest`, `noLateLockTest`,
  `noRevivalTest`); `durability_nowbs` 1 passing (`equivocationTest`),
  `durability_rollback` 1 passing (`rollbackTest`), `durability_splitlock` 1
  passing (`lockLossTest`). Each negative test reaches a state where the named
  property is false.
* TLC exhaustive, `durability_ok_nv1`, `Safety`: **no violation**;
  14,447,746 states generated, 3,622,266 distinct, depth 36, 0 left on queue,
  1 min 42 s. (With `NV = 1` a nonnil relock to a *different* value is not
  exercised; nil vs. nonnil equivocation is.)
* TLC `durability_ok` (`NV = 2`), `Safety`: NOT completed within the session
  deadline (> 11.5 M distinct states at depth 24 with 3.3 M queued when last
  observed). No result is claimed for it.
* TLC negative controls (all exit 1, counterexample found):
  `durability_nowbs` / `Safety` (57 distinct), `durability_rollback` /
  `Safety` (575 distinct), `durability_splitlock` / `Safety` (232 distinct);
  per-property: `durability_nowbs` / `NoEquivocation` (2,015 distinct),
  `durability_rollback` / `NoEquivocation` (7,342 distinct),
  `durability_splitlock` / `LockPreserved` (290 distinct).
* At baseline, Apalache inductive checking was not attempted.

### Second investigation: two-nonnil-value induction

**PASS** for `durability_ok`: one signer; heights `{0,1}`; rounds `{0,1}`;
kinds `{generic, PC}`; values `{nil,1,2}`. Apalache checked all three obligations:
`init => Inductive`, `Inductive and step => Inductive'`, and
`Inductive => Safety`. The invariant holds for **every execution length within
those finite domains**, not just a bounded trace prefix. This is induction over
the original `init`/`step`, not a replacement of them by stronger voting guards.

`results/durability2-induction-v3.log` records NoError for all three obligations,
44 invariant clauses, and final exit 0 (172,771 ms reported by Quint). This closes
the two-competing-nonnil-value *abstract safety* gap without waiting for the
unfinished TLC graph. It does not turn that graph into a completed graph, and
it does not establish an unbounded-height/round theorem or Rust refinement.

Fresh typechecks and deterministic tests passed: 12 in `durability_ok`, plus the
three existing negative-control witnesses (15 total). The witnesses retain their
expected violations; a failing toy rule has not silently been repaired by the
new invariant. Output: `results/durability2-tests.log`.

Reproduction (same environment as above; shared host memory admission and a
per-proof deadline):

```sh
export _JAVA_OPTIONS='-Xmx4G -XX:ActiveProcessorCount=2'
flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock \
  timeout --kill-after=10s 590s "$Q" verify durability.qnt \
  --main durability_ok --inductive-invariant Inductive --invariant Safety \
  --server-endpoint localhost:8913
```

Two earlier attempts are **not** proof passes: v1 did not acquire the shared
admission lock within 120 s (exit 1; empty log); v2 passed initialization but
failed translating the induction initializer because `signed` was used before
assignment. The compact finite memberships and their ordering repair that
initializer. The v2 error log and initial typecheck error are retained. Tool
warnings in the logs are not model counterexamples.

The source audit in [durability2-audit.md](durability2-audit.md) distinguishes
external acknowledged-write/nonrollback, atomic-all-regions, single-owner and
consistent-load axioms from runtime checks. It also covers same-process
fail-stop/poisoning, old-or-new ambiguous failures and callback-generation
publication composition. The model assumes that boundary; it does not prove it.

The optional `durability2.qnt` instance has heights and rounds `{0,1,2}` with
the same three values. Its induction attempt **TIMED OUT** at 590 s (exit 124)
during preservation. No induction result is claimed for that larger domain;
initialization and partially completed preservation checks are not a proof.
The verifier and its owned JVM were gone after timeout. Output:
`results/durability2-induction-h2r2.log`. Its two deterministic tests pass,
including `threeRoundRecoveryTest` (nonnil1 → nil → nonnil2, crash cuts and three
heights), and `preparedRetirementOverapproxTest` (the broad safety abstraction
can retire a prepared intent before a fence). The latter explicitly demonstrates
why signature safety alone is not an agreement-kernel lock-origin refinement.

`durability2-authority.qnt` separately adds ghost irreversible authorizations
and an **explicit operational retirement fence**: every pending intent must
match the durable current image before its bounded intent storage is cleared.
No ghost history or safety conclusion is read by that guard. This corresponds
to the concrete synchronous `commit` → `materialize` → checkpoint ordering,
not an extra condition inserted into the original broad model. It asserts
no-equivocation of irrevocable authorizations, actual-signature inclusion, and
durable lock origin. One negative-control witness deliberately bypasses the
fence and loses lock origin while broad `Safety` still holds; this is a toy
control-flow counterexample, not a demonstrated Rust bug. All **six** witness
tests pass, including bounded round/height forgetting while authorization
history persists and actual `signed` remains empty. Test output:
`results/durability2-authority-tests-v4.log`.

**PASS** for this operational wrapper's complete induction at the same bounds
as the primary result (two heights, two rounds, two kinds, nil plus two nonnil
values): `initAuthority => AuthorityInductive`, preservation by `stepAuthority`,
and implication of `AuthoritySafety`. The log records all three NoError results,
54 invariant clauses, final exit 0, 166,786 ms reported by Quint:
`results/durability2-authority-induction.log`. The protocol/queried invariants
were unchanged during verification; subsequent additions were deterministic
witnesses and their isolated negative-control helper, not part of `stepAuthority`.
This establishes the bounded authorization/forgetting bridge, **not** a full
Rust-to-kernel refinement or proof of quorum/polka justification.

```sh
export JVM_ARGS='-Xmx4G -XX:ActiveProcessorCount=2'
flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock \
  timeout --kill-after=10s 590s "$Q" verify durability2-authority.qnt \
  --main durability2_authority --init initAuthority --step stepAuthority \
  --inductive-invariant AuthorityInductive --invariant AuthoritySafety \
  --server-endpoint localhost:8913
```

## Independent unbounded-domain current-image theorem

**PASS** in Lean 4.19.0: [`durability_unbounded.lean`](durability_unbounded.lean)
proves the one-signer operational current-image protocol for arbitrary natural
heights/rounds, arbitrary value type, and arbitrary execution lengths (including
every finite prefix of an infinite execution). Both actual images still contain
only two current intent/own slots and one lock; history is ghost-only. The
explicit rules include prepare/checkpoint/sign/publish cuts, last-image crash
recovery, the operational retirement fence, and arbitrary strictly monotone
round/height jumps. The proof derives authorization/signature/publication
no-equivocation, actual-signature inclusion in authority, working/durable lock
origin and coverage, monotone durable frontier, and no revival of durably retired
keys. The durable lock may precede actual signature production.

Two fresh trust-level-zero, two-worker compiles exited zero; theorem axiom
reports contain only standard Lean axioms, no custom axioms or proof holes.
Symbolic witnesses include crash/re-signing, nil and competing-value relock,
retirement/forgetting, publication, and actual signatures at every natural
frontier. Scope, operational differences from Quint, commands, logs and pins are
in [DURABILITY_UNBOUNDED.md](DURABILITY_UNBOUNDED.md). This independent result does
not complete the timed-out larger Apalache induction or unfinished TLC graph,
and does not prove Rust/storage/cryptographic or whole-agreement refinement.

## Limits (read before citing)

* Not a refinement proof of `AtomicBlockStore`, `DurableStore`, the image file,
  filesystems or devices: atomic whole-image replacement is an **assumption**.
* No transport, STP, gossip, quorum, or agreement claims.
* Hand-written correspondence to the Rust code; not extracted or checked
  against it.
* Quint/TLC/Apalache results retain their stated finite bounds; TLC is exhaustive
  only for its completed domain. The independent Lean theorem removes domain
  enumeration only for its explicit one-signer abstraction. `quint test` runs
  are deterministic witnesses, not proofs; no simulation result is claimed as
  verification.
