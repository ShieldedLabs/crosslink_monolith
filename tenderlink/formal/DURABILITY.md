# D28 durable signing authority: abstract Quint model

`durability.qnt` is a small, finite, standalone Quint 0.35.0 model of the
discipline D28 uses so that one honest signer can crash at any point without
equivocating or losing a lock. It is an abstraction *above* storage and STP. It
says nothing about transport, quorums, gossip, Tendermint agreement, or the
bytes/codec/RocksDB behaviour of `AtomicBlockStore`.

## What is modelled

One signer, state split into:

* `vol` — the volatile working image (`Engine` RAM / buffered workspace);
* `dur` — the last atomically committed **complete** image. A `Checkpoint`
  replaces it whole with `vol` (old-or-new, never mixed). This is the
  *assumed* contract of `AtomicBlockStore::replace_regions` /
  `DurableStore::open_buffered` barriers (D28-PROOF.md, "Persistence and memory
  are separate contracts"); it is assumed, not proved here.
* ghosts `signed` (every signature ever produced, survives crashes) and
  `published` (every emitted record).

An image holds the current `(h, r)`, a **bounded** per-kind current intent
(`intent: kind -> value | -1`, only for the current `(h, r)`), the precommit
lock `(lr, lv)`, and own signed records of the current `(h, r)`. History lives
only in the ghosts, as in D28 (no WAL, no intent history).

Actions and their D28 counterparts (tenderlink/src/d28.rs):

| Quint          | D28                                                                  |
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

## Bounds

`MAX_H = 1`, `MAX_R = 1` (heights 0..1, rounds 0..1), two kinds; values `0..NV`
with nil = 0. `durability_ok` uses `NV = 2`, `durability_ok_nv1` uses `NV = 1`.
Unbounded heights/rounds, multiple signers and arbitrary value domains are not
covered.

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

Observed on 2026-11-29 (quint 0.35.0, Apalache 0.62.4 distribution's TLC,
OpenJDK 25):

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
* Apalache inductive checking was not attempted.

## Limits (read before citing)

* Not a refinement proof of `AtomicBlockStore`, `DurableStore`, RocksDB,
  filesystems or devices: atomic whole-image replacement is an **assumption**.
* No transport, STP, gossip, quorum, or agreement claims.
* Hand-written correspondence to the Rust code; not extracted or checked
  against it.
* Finite bounds above; TLC results are exhaustive only for those bounds.
  `quint test` runs are deterministic witness tests, not proofs; no
  simulation result is claimed as verification.
