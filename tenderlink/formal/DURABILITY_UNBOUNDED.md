# Unbounded-domain proof of the bounded current signing image

**PASS — independent Lean 4.19.0 proof**, checked on 2026-11-29. The theorem is
about the explicit one-signer operational machine in
[`durability_unbounded.lean`](durability_unbounded.lean), not the Rust program.
It removes enumeration bounds on heights, rounds, values and execution length
from this durability abstraction. It does **not** complete or relabel any finite
Quint/TLC/Apalache attempt: the three-height/three-round Apalache attempt remains
a timeout, and the two-nonnil TLC graph remains unfinished.

## Exact machine and operational boundary

* Heights and rounds are arbitrary `Nat`; nonnil values have arbitrary type
  `V : Type u`, with no finite-domain or decidable-equality premise. `Option V`
  denotes nil versus nonnil. A further outer `Option` denotes absent intent.
* There is one honest signing identity, one working image, and one last durable
  image. Each `Image` contains only its current `(height, round)`, **two** optional
  intent slots, two materialized-own bits, and one optional `(round, value)`
  lock. It has no history field. The generic kind represents one PV-like vote
  channel and the other is PC; separate ENTER and proposal/body signing paths
  are omitted, not identified with an additional independently signed channel.
* `authority`, `signed` and `published` are unbounded **ghost predicates** in
  `State`, outside both images. They are proof instrumentation, not executable
  storage or an implementation WAL. A history records semantic choices, not
  signature bytes. Re-signing the same choice can produce different bytes.
* An own bit names the record reconstructed from that slot's current intent.
  This encodes Quint's set of current own semantic records compactly. Preparing
  an empty slot clears that slot's bit: an absent intent names no own record,
  so this does not remove an existing semantic own record. Publication still
  requires a materialized own record in **both** working and durable images.

The complete transition relation is `Step` (source lines 111–126):

| Transition | Guard/effect |
|---|---|
| Prepare | Empty current per-kind slot; a nonnil PC respects the existing lock value or has a strictly later round. Write intent and the new PC lock together in RAM. No existing choice can be overwritten. |
| Checkpoint | Atomically replace the complete durable image by RAM and add just RAM's current intents to ghost authority. No historical ghost is consulted. |
| Sign | Current intent exists, durable frontier and intent are identical, and working/durable locks are identical. Set current own bit and append the semantic signature. |
| Publish | Select a current materialized own record present in both images; append it to published history. |
| Round retirement | Strictly increase round; clear current intent/own slots, retain lock. `ReadyToRetire` first requires every pending current intent to be identical in the durable image. |
| Height retirement | Strictly increase height; start round zero and clear current slots and lock, with the same retirement fence. |
| Crash | Discard RAM and load the last complete durable image; ghosts persist. |

`roundJump` and `heightJump` explicitly allow **any strictly larger natural
target**, not only `+1`. The `round` and `height` constructors are convenience
`+1` cases of the same proved rules. No ghost history, no-equivocation conclusion,
lock-origin conclusion, or agreement predicate occurs in any action guard.
`ReadyToRetire` quantifies over records solely to compare the two current slots;
it is not a query to the ghost authorization set.

### Relation to the existing Quint model

This is the positive `durability2-authority.qnt` discipline: complete-image
checkpoint, bounded current slots, PC/nil lock behavior, immutable intent,
write-before-sign and committed-own-before-publication, last-image recovery,
and the explicit operational retirement fence. It is **not** the broader
unfenced `durability.qnt` scheduler. The latter intentionally admits prepared
PC retirement that can lose authorization origin despite signature safety.
The existing Quint positive rules/files have not been changed.

Differences are explicit: unbounded naturals/value type replace enumerated
integers; direct monotone jumps extend the `+1` Quint actions; two own bits
replace a current-record set; checkpoint may stutter when the images are already
equal. Such a stutter cannot introduce a new authority record in a reachable
state because durable current intents already belong to authority. Relocking
abstracts polka justification exactly as in the durability models; this file
does not establish the agreement kernel's polka/roster/evidence obligations.

## Derived results, not guards

`initial_invariant`, `invariant_step` and `reachable_invariant` prove a genuine
base/preservation induction over the explicit operational relation. The
strengthening says:

1. Every authorization lies below the durable and working frontiers; a
   same-frontier record equals that image's immutable current intent.
2. Durable frontier is no later than working frontier. At equal frontiers,
   every durable choice remains identical in RAM.
3. Durable current intents belong to authority. Every own record was signed,
   every signature was authorized, and every publication was signed.
4. Current nonnil PC intents name the same-round lock. Locks are not from the
   future. Each durable lock has an authoritative PC origin; each working lock
   has an authoritative origin or its current prepared PC intent as origin.
5. Every authoritative nonnil PC at an image's current height is covered by
   its lock at that round or a later round, with equal value at equal round.

Checkpoint preservation derives new authorization uniqueness from (1) and
immutability: old same-key authority must equal the new current intent, while
strictly retired authority cannot be a current key. It never assumes uniqueness
as a checkpoint guard. The retirement fence turns a prepared lock's origin into
an already committed authorization before its current slot is forgotten.

`reachable_safety` (line 512) derives all of:

* No equivocation of irreversible authorizations, actual semantic signatures,
  or published records, including nil/non-nil conflicts.
* Actual signatures are a subset of authority; publications are a subset of
  signatures and hence authority.
* Working and durable authorization, lock origin, and lock coverage; in
  particular every signed nonnil PC at the durable height retains a covering
  durable lock. A durable PC lock can exist before any signature bytes exist.
* No signature is ahead of either working or durable frontier, and disk is not
  ahead of RAM.

`execution_safety` applies this to every observation index of any infinite
`Nat`-indexed execution. `Path.durable_monotone` proves that durable frontiers
never move backwards along arbitrary continuations. `retired_never_current`
proves that a **durably** retired frontier is never current again, even after
crashes. A merely volatile retirement may be lost on a crash; the theorem does
not falsely claim RAM is globally monotone. `checkpoint_no_recreation` proves
checkpoint cannot newly authorize a retired key.

## Kernel-checked nonvacuity and negative control

The `Witness` namespace contains symbolic proofs, not bounded simulations:

* Prepared PC/lock then crash: no authority and the fresh image is restored.
* Checkpointed PC lock/authority while actual signed history is still empty.
* Actual sign, crash, and identical semantic re-signing.
* Nil PC retains the previous lock; later nonnil relock accepts arbitrary `x`
  and `y` (including distinct competing values when the type has them).
* Round/height retirement and recovery clear bounded current slots; old
  authorization persists only in ghosts; round retains the lock, height clears
  it, with no signature production needed.
* Publication after materialization and its second checkpoint.
* `arbitrary_frontier h r` and `arbitrary_signature h r x`: every natural
  frontier is reachable, and a nonnil signature can be produced there.
* `pending_not_ready` rejects retirement of an uncommitted PC intent.
  `unfenced_loses_origin` deliberately bypasses the fence and proves lock-origin
  loss with an empty signed history. That sequence is **not** a `Step` execution
  and is not a demonstrated Rust bug.

## Reproduction and retained evidence

From repository root, using an official Lean **4.19.0** installation (no mathlib,
Lake package, SMT solver or native proof oracle):

```sh
L=/var/tmp/d28-unbounded-20261129/tenderlink/formal/results/unbounded-toolchain/lean-4.19.0-linux
ulimit -v 4194304
flock -s -w120 /home/sam/.cache/serenum_release/memory-perf.lock \
  timeout --kill-after=10s 600s "$L/bin/lean" -t0 -j2 \
  tenderlink/formal/durability_unbounded.lean
sha256sum -c tenderlink/formal/results/durability-unbounded-pins.sha256
```

`-t0` is trust level zero and `-j2` limits workers. Each retained invocation
ran in a fresh process under the shared admission lock and 4-GiB virtual-memory
cap; both exited zero without warnings. Logs:
`results/durability-unbounded-check1.log` and
`results/durability-unbounded-check2.log`. They include UTC times, the exact
command, source hash, Lean version/commit and executable/shared-library hashes.
The proof's `#print axioms` output reports only Lean's standard `propext`,
`Classical.choice`, and `Quot.sound` (some witnesses need fewer or none).
There are no custom axioms, `sorry`, `admit`, `unsafe`, or native-decision oracle.
The source imports only `Std`; the normal Lean distribution and kernel remain
trusted. The compiler executable/shared-library pins are evidence of the checked
installation, not a proof of that installation or of its source bootstrap.

## Limits that remain

This closes the **finite-domain durability abstraction** gap, including the
bounded-current-image authorization/forgetting and lock bridge. It is not a
checked Rust-to-machine refinement, a proof of all tenderlink agreement, or a proof of
physical persistence. The handwritten implementation correspondence and external
contracts in [durability2-audit.md](durability2-audit.md) still apply: one live
owner per signing identity, stable context/cryptography, acknowledged writes
never rolling back, atomic complete-region replacement, honest consistent load,
and fail-stop use after ambiguous storage errors. Old-or-new ambiguous failure
is represented by pre-checkpoint crash or checkpoint then crash, with no later
signing from an uncertain image. Stale backups and split-row atomicity are not
permitted by the assumed storage contract. No production code, live node,
physical database, key, transport or quorum behavior was exercised here.
