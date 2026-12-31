# Tenderlink physical retention and callback lifetime checks

This is a defensive, local abstraction audit of baseline `e1ccfcd53`. It changes
no Rust, wire protocol, deployed system, or production test. It supplements—not
replaces—`README.md`, `KERNEL.md`, `DURABILITY.md`, and `../PROOF.md`.

## Claim and proof decomposition

The target gap is the detailed model's metadata-only VC: its agreement result
does not prove the actual three-body/four-certificate-region allocator or tagged
callbacks. The new models separate three obligations:

1. `retention_pool.qnt`: physical writes to unreferenced positions cannot mutate
   an active role's expected content. An unpublished proposal intent reserves
   its body too. A checkpoint holds its **own whole image**, not dangling pointers
   into the mutable workspace. Replacing/restoring that image preserves these
   snapshots. With four regions and at most three active certificate roles, at
   least one staging region exists. There is no analogous unconditional free-body
   promise: three distinct body roles can exhaust the three bodies.
2. `retention_callbacks.qnt`: an arbitrarily sampled exported callback tag cannot
   attach to a different acquisition, even if its exact header is reacquired in
   the same physical slot, unpublished state is lost in a crash, or generation
   numbers restart at a higher height. The lemma needs a publication fence before
   export, height and generation checks, nonwrapping generation allocation, and
   recovery of the latest committed image. It does **not** permit restoring an
   older acknowledged snapshot.
3. `retention.qnt` and `retention_tests.qnt`: a larger source-shaped combination
   with actual 3/4 positions, SLOT/VC/PEND and ENTRY/VC/PEND, exact header salt,
   pending old-round DEC, separate validity latches, local proposal intent,
   lock snapshots, whole-image checkpoint/crash, delayed/duplicated callbacks,
   generation reset at trusted higher INIT, and authority publication. This is
   checked with deterministic tests and sampling; no exhaustive or inductive
   result for this larger combined model is claimed.

The small lemmas are separately inductive; composition with the detailed model
and the Rust implementation is a reviewed, handwritten argument, **not** a
machine-checked refinement. In particular these models do not derive quorum
intersection or agreement. `pinExisting`/`pinOld` abstract admission of a fully
verified certificate. The actual quorum/signature kernel must establish its
provenance and uniqueness. They intentionally allow even an invalid-body pending
certificate to test that pending status alone cannot authorize decision.

## Exact source mapping

All paths below are relative to `tenderlink/`, on baseline `e1ccfcd53`.

| Obligation | Actual Rust guard/transition | Model / qualification |
|---|---|---|
| Bound body positions | `src/engine.rs:1124–1133`: `slot_free` scans `0..3`; `slot_used` includes SLOT, VC, PEND and **unpublished** proposal intent | Body-pool lemma has 3 positions/3 roles plus one reserved intent; allocation can fail when full. It may alias multiple roles to one position. |
| Bound certificate positions and leave staging scratch | `src/engine.rs:1134–1142`: scan `0..4`, excluding ENTRY/VC/PEND | Certificate-pool lemma has 4 positions/3 roles. Four is not four retained histories. |
| Never overwrite active reference | `core.rs:455–478` installs only in a free position, or shares an already-used position with the **exact stored Header**; `src/engine.rs:1371–1407` stages all certificate rows/header in a free region before attaching | Pool expected-content ghost snapshots are not storage. Main model has explicit exact-header aliases; certificate digest is an injective full symbolic record. |
| Exact header is stronger than body ID | `src/engine.rs:404–410` hashes full header bytes and signature for identity; `core.rs:328–341,457–463` use exact identity/header | Header salt distinguishes two exact headers naming the same body. The model does not equate equal body IDs with equal headers. |
| New acquisition identity | `core.rs:466–473` and `src/engine.rs:1588–1598`: assign current `next_generation`, checked-increment, commit | Callback lemma allocates distinct generations within a height until a finite bound. `birth` is a never-restored **ghost** event ID exposing reuse; it is not a proposed extra durable field. |
| Callback admission | `core.rs:528–551`: active engine, current height, exact header and generation in SLOT or PEND; reject changed determinate latch; commit; only Valid invokes `resolve_id` | Main callback action restricts target roles to SLOT/PEND. Pure VC is not a callback target. One-position lemma abstracts an arbitrary eligible retained reference. |
| Validity propagation is not reference replacement | `core.rs:272–276,493–515`: only a freshly evaluated Valid copy may upgrade matching body IDs across SLOT/VC/PEND | `freshCopy`/`resolve` preserve exact header, position, generation, certificate and lock. Invalid never propagates to another copy. Sound host validity and collision-free body IDs remain assumptions. |
| Pending first evidence stays pinned | `core.rs:479–491`: an existing PEND is not displaced by a second DEC; only matching-ID Valid can resolve it | `pinOld` is enabled only for absent PEND. The model may pin an old-round DEC, independently of current round. |
| Decide only after validity | `core.rs:585–615`: PEND with status Valid first; current PC quorum may pin current SLOT | `decide` reads actual physical PEND data and requires its validity latch. `publishDecision` also requires checkpoint equality. |
| VC and lock distinction | `core.rs:672–714`: current T body + current polka installs VC; only Prevote branch locks and creates nonnil PC intent; late VC in Precommit does not relock | Main model separates `pinExisting(1,...)` from `lockPC`; tests exercise a later VC without changing an older lock. It does not model a full prevote/timeout phase machine. |
| Round retirement | `src/engine.rs:1409–1455`: replace ENTRY, drop SLOT and proposal intent/publication, preserve VC/PEND/locks/generations | `nextRound` replaces ENTRY and drops SLOT. It abstracts verified timeout/jump admission and has no future-vote bank. |
| Local proposal candidate reservation | `src/engine.rs:1498–1536`: check current ProposalTag/own PV, require Valid, take free position, copy VC body or write fresh body, persist proposal intent; `1540–1603` completes signed header/generation/publication | Main `stageProposal` reserves before `completeProposal`; pool lemma protects reserved contents even across checkpoint/crash. Signing and exact intent crash cuts belong to the durability work. |
| Published proposal intent is **not** a permanent body lease | `src/engine.rs:1127–1133`: intent contributes only while `!proposal_published` | Never assert that an old published intent's physical slot remains unchanged after its active role is dropped. Its signed semantic choice persists separately. |
| Trusted higher INIT | `src/engine.rs:1034–1066`: reject nonincreasing height; reset roles and generation counter | Callback lemma allows context-free repeated header IDs across heights, so its height check is conservatively necessary even without relying on header hash binding. No roster/parent authorization theorem is added. |
| Checkpoint body references | `src/engine/durable.rs:285–327`: full prepared image/ranges replaced as one transaction; `970–1067` metadata binds body length/digest and writes bodies/headers; `431–495` body/metadata writes mark publication dirt | Models assume complete old-or-new image replacement and survival of acknowledged commits. They do not prove the codec/cache/backend implementation or physical device durability. |
| Recover reference validation | `core.rs:939–1013`: range, exact header identity, height, signature, body length/hash, group/count/digest and VC/PEND kind/value/round; `recovery.rs:6–143` scalar/intent/publication checks | Small pool proof concerns correctly formed snapshots and allocator transitions. Arbitrary corrupt bytes must fail these actual guards; that parser/recovery proof is not included. |

### Every inspected tag/publication export site

* `core.rs:517–523`, public `Engine::body_tag`: computes a tag but **does not
  itself checkpoint**. A custom buffered-storage adapter that lets this tag
  escape must first fence the referenced body/header/generation/next-generation
  image. Do not infer this obligation merely from the tag's type.
* `core.rs:748–781`, `periodic`: publication checkpoint precedes `Sink::retry`;
  retries every SLOT/PEND that is not Valid (#521; formerly only
  indeterminate ones) and deduplicates their exact shared ref.
* `runtime.rs:588–604,636–675`, `HostWork::schedule`: publication checkpoint
  precedes direct tag creation (`643`) and owned validation-body copies. The
  asynchronous result later calls `validity` with the frozen tag (`726–735`).
  Superseded validations are retained only while their tag remains current
  (`645–646`); the model is stronger by allowing arbitrarily old queued results.
* `runtime.rs:1627–1645`, snapshot's `body_tag` is only a validity-reason lookup,
  not a new asynchronous validation. Actual `host.access` exports that include
  retained evidence are fenced at `1729–1733` and `1873–1876`. The catch-up-only
  snapshot at `1798–1818` has no pending body or certificate.
* `src/engine.rs:1599–1601`, completed local proposal fences even when Guided
  emission is a no-op, since retained headers/tags may escape through host or
  transport APIs. `request_proposal` fences before `Sink::acquire` (`1457–1470`).
* `Sink` callbacks are synchronous/nonblocking and must not retain borrows
  (`src/engine.rs:495–502`). Runtime explicitly copies a bounded body into an owned
  validation request. This audit does not prove arbitrary external Sink/storage
  implementations obey the contract; no global whole-node borrow/heap audit or
  exhaustive search of all downstream custom adapters is claimed.

### Failure/poison is a different premise from ordinary allocator preservation

The models' ordinary transitions are successful operations on a well-formed
workspace. A write may fail after changing **unreferenced** staging data; it must
not allow continued output from a mixed working state. `Storage` documents this
contract at `src/engine.rs:590–601`. `Engine::finish` deactivates on Storage/Corrupt/
Exhausted (`1008–1012`). `DurableStore::mutation_result` poisons every failed
mutation (`durable.rs:223–231`), `ready` rejects poisoned use (`217–223`), and
`flush` clears dirty flags only after successful replacement (`285–318`). Drop
is not a commit. Reopen/recovery must discard the working state and revalidate
published references; a failed barrier cannot be retried as authority.

Our `crash` returns the most recently acknowledged whole snapshot. It is not
permission to restore an older valid-looking backup, roll a key back, mix old
metadata with new bodies, or continue after a failed mutation. Rollback of
**unpublished** generation assignments is allowed, but no tag may have escaped
from that state. The toy missing-fence negative control distinguishes this
case. Backend atomicity/nonrollback and error-after-apply behavior are separate
durability obligations, reviewed in the companion investigation.

## Results

Observed on 2026-11-29 with Quint **0.35.0**, Apalache **0.62.4**, Node
**25.8.1**, and OpenJDK **25.0.2**. The source files inspected here have no diff
from `e1ccfcd53`; the worktree started at formal-only commit `8e27c651f`.

| Check | Exact finite domain / result |
|---|---|
| Body-pool induction | **PASS**, initialization + preservation + implication of `safety`; 3 positions, 3 active roles plus one reserved unpublished intent, four symbolic content IDs `{0,1,2,3}`; working and latest committed image. Arbitrarily long executions within the domain. |
| Certificate-pool induction | **PASS**, same three obligations; 4 positions, 3 roles, four symbolic content IDs; snapshot coherence plus at least one free region when no intent is reserved. Actual certificate allocation has no intent reservation, so that condition always holds. |
| Callback anti-ABA induction | **PASS**, same three obligations; working/committed images, heights `{0,1}`, up to 4 generation allocations per height, up to 5 total allocation events, three exact-header IDs, three validity states, one arbitrary persistent sampled tag. NoTag is separate from that tag's fields. |
| Detailed combined model | **PASS sampling only** (re-run for #521 on 2026-12-11), 10,000 traces, each up to 150 transitions, requested seed `2811`, two evaluator workers. 3 bodies/4 regions; heights `{0,1}`, rounds `{0,1}`, IDs `{1,2,3}` with `{1,2}` valid, two exact-header salts, up to 4 generations/height and 6 total allocation events. Checks reference/certificate/lock coherence, callback ABA monitor, validity of semantic outputs, and local non-equivocation. |
| Typechecking and deterministic tests | **PASS** (re-run for #521 on 2026-12-11 with the two-answer callback guard; same counts), all four model/test files; **33 tests**: 24 detailed traces and 9 modular/control traces. Reachable PC publication, pending decision, slot reuse, crash, exact alias, old-round DEC, and stale callback rejection prevent a solely-vacuous safety result. |
| Toy negative controls | **PASS**, expected bad states reached after independently removing intent reservation, generation matching, height matching in a context-free-header abstraction, or callback publication fencing. These are abstract model variants, not real-system reproductions. |

`results/retention-induction.log` contains all three obligation sets (10.4s,
9.4s, 10.7s reported respectively). `retention-tests.log` names every test;
`retention-sampling.log` reports the final sampling run (125.3s). No unfinished
state graph or failed tool invocation counts as a proof. No new Rust test or
full suite was run in this worktree. The results are formal-only and do not
requalify the production binary.

The combined model's `publishPC` represents **semantic, barriered authority
publication**, not the actual `materialize`/signer invocation. Its local
non-equivocation assertion is for that abstract output history. The model does
not distinguish every precommit-intent versus actual-signature microstep;
actual signature provenance/linearization is a companion durability/kernel
obligation. The pool lemma makes no claim that retaining a role means its local
signature has already been produced.

Reproduce from `tenderlink/formal` (set `QUINT` if node_modules is elsewhere):

```sh
export QUINT=/home/sam/dev/crosslink_monolith/tenderlink/formal/node_modules/.bin/quint
sh retention_run.sh test
sh retention_run.sh prove
sh retention_run.sh sample
grep -v '  RETENTION.md$' results/retention-sha256.txt | sha256sum -c -
```

`prove` and `sample` use the shared admission lock, bounded 600-second commands,
at most two workers/processors, and at most a 4 GiB Java heap. Reproduction logs
should be redirected to new files if preserving this exact evidence set. The
original manifest remains unchanged: its `RETENTION.md` entry pins the historical
report at commit `92e5734912246276d018d977c8251afad3a29277`, before the Lean
follow-up below. All other entries still check the current files. The new
`retention-unbounded-sha256.txt` pins this updated report; neither manifest changes
the directory's shared `SHA256SUMS`.

The first attempt to induct the larger combined record model passed its initial
state obligations but failed before preservation: Apalache reported `vol is used
before it is assigned` because the proposed inductive predicate had no explicit
finite generator for the nested Image record. This is a tool/model-encoding
failure, not a counterexample and not a proof. Its log is retained as
`results/retention-induction-initial.log`. The small typed lemmas above avoid
that encoding problem rather than pretending the combined model was proved.

## Unbounded core-only Lean follow-up

Observed **PASS** with Lean **4.19.0**, commit `6caaee842e94`, `import Std` only.
There is no Mathlib, SMT oracle, `sorry`, `admit`, user axiom, or native-decision
oracle. `#print axioms` for the main results and witnesses reports at most Lean's
standard `propext`, `Classical.choice`, and `Quot.sound`. Elaboration checks kernel
proof terms; the Lean toolchain itself remains trusted. Sources contain no
execution-depth, symbolic-content, height, generation, or acquisition-count limit.

| File / theorem | Conditional claim |
|---|---|
| `retention_unbounded_pool.lean`, `reachable_safe` | For arbitrary `Pos`, `Role`, and `Content` types and every finite execution length, all active references and the optional unpublished intent equal their attached expected contents in **both** working and saved images. `Content` may itself be any complete body/header/certificate record. Free-position write, exact stored-content attach/alias, drop, reserve, finish, whole-image checkpoint, crash, and stutter preserve this property. |
| Same file, `certificate_spare` | Exactly four positions and three roles leave at least one free position when no intent is reserved, for arbitrary contents and histories, including aliased roles. This is not an unconditional spare-body claim. |
| `retention_unbounded_callbacks.lean`, `callback_same_acquisition` / `callback_same_birth` | For every reachable state and **every previously exported tag**, retained acquisition + matching current height/generation/header imply the very same acquisition, including its never-restored ghost birth ID. Heights/generations/clock are unbounded `Nat`; headers have arbitrary type and may repeat exactly. |
| Same file, `fresh_rejects_old_exports` | A fresh allocation cannot accept any earlier exported tag as its identity, even when its header is identical. It follows from allocation, checkpoint/export, reset, and crash transitions—not an assumed unique-tag or no-ABA premise. |

The callback abstraction is stronger in resource cardinality than the finite
one-reference lemma: it keeps an arbitrary list of retained acquisitions/aliases
and an unbounded list of **all** exported tags. Allocation prepends a fresh
acquisition while older ones may remain; retirement/sharing may select any records
already retained, in any order and with duplicates. Thus no sampled-tag reduction
is needed. These lists and birth clock are proof ghosts, not proposed unbounded
implementation storage. Exact physical placement/role admission is deliberately
forgotten and belongs to the pool lemma/manual source correspondence.

The inductive predicate derives two facts from the operational rules: retained
generations at one height identify one acquisition, and each exported tag leaves
a watermark in both images. At its height, `nextGen` stays strictly above that
tag's generation. Higher INIT may reset it to 1 only at a strictly larger height.
Checkpoint copies the full work image; crash restores the latest saved image but
not the ghost birth clock or exported history. Export requires work/saved equality
(the publication fence). Unpublished allocations and even unpublished height
changes may roll back; the **exported** watermark cannot. No rule is guarded by
the desired uniqueness/no-ABA conclusion. `Matches` projects callback identity;
actual status checks/updates only restrict admission or stutter on these fields.

Nonvacuity is kernel-checked as reachable traces plus evaluated conclusions:
reserved intent and active reference survive checkpoint/write-elsewhere/crash;
an old exported callback is accepted for its original acquisition after crash;
the identical header reacquired at the same height is rejected by generation;
reset/reacquisition with generation 1 is rejected by height; and an old acquisition
can remain callback-eligible alongside a newer acquisition with the same header.
Another reachable trace reuses generation 1 after an **unpublished** crash but
has a fresh birth ID and no exported tag. The pure missing-fence negative control
matches an old tag to a different acquisition; it is separately proved
**unreachable** under the fenced transition relation. This is an abstract control,
not a real-system reproduction.

Reproduce from `tenderlink/formal`, without emitting `.olean` files:

```sh
LEAN=/var/tmp/d28-unbounded-20261129/tenderlink/formal/results/unbounded-toolchain/lean-4.19.0-linux/bin/lean
"$LEAN" retention_unbounded_pool.lean
"$LEAN" retention_unbounded_callbacks.lean
sha256sum -c results/retention-unbounded-sha256.txt
```

Raw successful elaboration/axiom output is in
`results/retention-unbounded-pool.log` and
`results/retention-unbounded-callbacks.log`; commands, toolchain hashes, original
report hash, and unchanged finite-artifact verification are retained in
`results/retention-unbounded-environment.log`. No binary/cache is committed.
These resource lemmas do **not** prove actual signature provenance, verified
certificate admission, exact byte/hash identity binding, Rust refinement, parser
correctness, backend atomic replacement/nonrollback, or machine-u64 no-wrap.
Public `Engine::body_tag` still does not flush; the integrated `HostWork` fence
remains essential. Failed writes still require engine/storage poison and recovery,
not an ordinary successful transition in these models. No production change or
new Rust-suite run is claimed.

## Trusted boundary and remaining gaps

* Injective symbolic body/header/certificate identities, correct verification,
  unique authorized height/roster/parent and sound validity. No signature,
  canonical-byte parser, hash collision, hostile decoder or chain-state proof.
* The allocator lemma deliberately allows more role attach/drop schedules than
  Rust. It proves content noninterference, not semantic admission of every role.
  The source-shaped tests connect semantic admission to the separately verified
  kernel only by a manual mapping.
* No multi-node agreement theorem follows from these resource lemmas alone.
  No quorum or old-polka unlock proof is smuggled into their safety assertions.
* No liveness/fairness axiom; bodies/requests may be dropped or delayed forever.
  Fixed slots can cause safe exhaustion or starvation. No STP, Merkle/chunk
  transport, CPU/admission bound, byte/RSS, host cancellation-safety, adaptive
  corruption, or whole-node ownership proof is established.
* The Quint models use mathematical integers with explicit finite limits;
  their induction covers arbitrarily long executions **within those domains**.
  The Lean resource/callback lemmas above remove symbolic-content and counter
  bounds for those abstractions, not for the combined Quint protocol model.
  Implementation checked exhaustion/no-wrap remains a separate machine-arithmetic
  obligation, not a consequence of using unbounded `Nat`.
