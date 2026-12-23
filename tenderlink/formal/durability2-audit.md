# Tenderlink durable-authority implementation assumption audit

Scope: local defensive source inspection, no production Rust changes, no live
network. Paths/line numbers below refer to the source present at baseline
`8e27c651f`. This is a handwritten correspondence, not Rust refinement or a
filesystem/device proof. Formal results are in [DURABILITY.md](DURABILITY.md).

## Exact external axioms

1. **Acknowledged barriers do not roll back.** Once replacement returns success,
   that complete image (or a later successfully committed image) survives recovery.
   Old-or-new is permitted for an interrupted/ambiguous replacement, not as
   permission to lose a previously acknowledged signing choice. The wording in
   `atomic.rs:37–43` includes both a successful durable commit and an old-or-new
   crash contract; the former is essential. Merely atomic-but-rollbackable storage
   does not suffice (`durability_rollback` is an abstract counterexample).
2. **The transaction covers the complete authority and its referenced bytes.**
   `replace_regions` must atomically commit all selected ranges together, not
   each range separately (`atomic.rs:56–71`). Metadata, body contents and evidence
   must name one consistent logical image. Unchanged bytes outside selected
   ranges must actually equal the previous image; this caller invariant is not
   established by range-shape validation (`atomic.rs:6–22`). First initialization
   and legacy conversion must initialize every physical row.
3. **One live authority owner per signing identity.** A single writer exclusively
   controls the workspace/backend (`atomic.rs:25–50`). Non-Clone adapter ownership
   helps locally but is not a distributed lease, fencing token, or proof against
   a second signer using a copied key/database. An independently restored stale
   backup is outside the guarantee.
4. **Consistent and honest loading.** `load` returns the last committed whole
   image, exact fixed size; false means genuinely uninitialized, not corrupt,
   absent-one-row, unreadable, or stale data (`atomic.rs:27–35`). Storage and
   devices must honor acknowledged syncs. Byzantine modifications to both data
   and their unkeyed commitments are outside the threat model.
5. **Errors stop authority use.** A failed mutation/replacement may commit old or
   new; no subsequent signing/publication may use the uncertain working image.
   Discard it and load afresh. RAM publication (`MemoryStore`) alone does not
   provide physical durability. These are explicit assumptions of the abstract
   model's checkpoint/crash actions, not properties inferred from checksum use.
6. **Stable context and cryptography.** One authorized configuration/parent per
   height and namespace, uncompromised signer, collision-resistant value IDs and
   verified signatures are separate premises. PV/PC chain compatibility does
   not bind the entire tenderlink configuration hash. The model abstracts semantic
   signatures, not signature-byte determinism or cryptographic implementations.

## What the implementation actually checks

| Obligation | Observed code |
|---|---|
| Vote intent current key/kind/signer; existing semantic choice cannot change | `engine.rs:1178–1187,1218–1233` |
| Whole intent/evidence/lock fence before invoking vote signer | `engine.rs:1193–1197` |
| Non-nil PC establishes VC, valid round, lock and PC intent in one descriptor; fence before materialization | `core.rs:672–714` |
| Proposal body hash agrees with intent; checkpoint before header signer; durable publication after header/reference/generation update | `engine.rs:1540–1602` |
| Current-round retirement clears current intents, not lock; old own records are filtered by current height/round | `engine.rs:1144–1150,1409–1453` |
| INIT refuses lower/equal heights; saved signing authority ahead of host reconstruction waits rather than reinitializing below it; same-height configuration mismatch rejects | `engine.rs:1031–1035`; `runtime.rs:1749–1792` |
| Failed mutation/encoding/backend replacement poisons adapter and maps error to Storage | `durable.rs:217–233,284–318` |
| Failed barrier deactivates engine before future output | `engine.rs:975–1012` |
| Dirty bits clear only after successful replacement; discard cached image through into_backend; no drop flush | `durable.rs:211–214,284–325` |
| Only explicitly normalized countdown/grid updates can avoid publication dirt; complete other descriptor fields compare equal | `durable.rs:327–354` |
| Exact bounds/layout/version, canonical padding, metadata checksum and actual body digests checked on cold load | `durable.rs:169–179,1140–1198` |
| Descriptor lock/intent pairing, round bounds, PC/VC/slot relations, signer/kind/current own vote signatures and proposal intent | `recovery.rs:6–143` |
| Config hash rebuilt; retained header/body identity/signature checked; referenced certificate kind/signatures/digest checked before materializing intents | `core.rs:918–1028` |
| Image file read whole; exact size, magic and finalizer key checked; an image absent beside a journal, or of the wrong size or key, is corrupt, not fresh | `new_network/signing_image.rs:279–301` |
| A journal that fails its checksum or is shorter than it says is torn and ignored; a whole one is applied again on load and before the next replacement; a whole journal for another key or size is corrupt | `new_network/signing_image.rs:77–120,305–312` |
| Creation writes and syncs a temporary file, renames it to the image and syncs the directory; a replacement writes and syncs the checksummed journal of changed ranges, then writes and syncs those ranges in the image | `new_network/signing_image.rs:202–216,262–271` |
| Any failed read or write stops signing: the store goes to `Failed` and returns `Storage` | `new_network/signing_image.rs:284–289,322–337` |
| Either tenderlink file counts as existing signer state, whatever it holds; a failure to tell counts as state, so it cannot bootstrap fresh authority | `new_network/signing_image.rs:38–41`; `new_network/bft.rs:2463` |

Paths in the last five rows are beneath
`zebra-crosslink/zebra-state/src/`. Core/adapter paths are beneath
`tenderlink/src/engine/`; `engine.rs` is `tenderlink/src/engine.rs`.

### No stale-image detection claim

The image has unkeyed checksums and semantic cross-checks, not a trusted
anti-rollback counter outside the image. A previously valid complete image with
matching identity/configuration can satisfy all those checks. Generation numbers
inside that same image do not detect rollback of the whole image. Identity
binding prevents accidentally loading another key's image, not restoring an
older image for the same key. This is a required storage/deployment contract,
not an observed violation by the synced file adapter.

### Same-process continuation after an error

The concrete adapter does not rely on an immediate process crash. Every failed
staged mutation, encode or backend replacement passes `mutation_result`
(`durable.rs:225–233`), sets `poisoned = true`, and returns `Error::Storage` even
if the underlying error had another variant. `ready` (`217–223`) denies later
writes and barriers. `flush` (`284–318`) can mutate its encoding cache before an
ambiguous error, but leaves dirty flags set and cannot retry that cache after
poisoning; only consuming the adapter and reopening the backend is supported.

The engine's `checkpoint`/`publication_checkpoint` map *every* barrier error to
Storage before `finish`; `finish` (`engine.rs:1008–1012`) disables the engine for
Storage, Corrupt or Exhausted. Public mutating entry points finish-wrap their
inner result: `init` (`1022`), `supply_proposal` (`1496`), receive (`core.rs:212`),
validity (`526`), elapsed paths (`789,798`), recovery (`915`), and explicit service
(`gossip.rs:285–305`, which also publication-fences before `sink.send`). Subsequent
active operations check `active` and return Inactive. Signing and sink output
inside a failed operation stop at `?`; already-exported output from earlier
successful barriers is not retracted and remains authorized.

Runtime `tolerate_stale` (`runtime.rs:781–785`) ignores Stale/Invalid only; the
adapter's Storage error propagates. Its scheduling fence (`600–602`), completion
handlers (`714–735`), progress checkpoint (`1668–1673`), and main-loop calls
(`1859–1875`) all propagate failures with `?`, so the normal run returns rather
than later draining uncertain staged events. The outer task
`zebra-state/src/new_network/bft.rs:3393–3395` logs that tenderlink stopped; it does not
retry that engine in place. A later recovery must use a fresh backend load.

This is a claim about the supplied `DurableStore`, not an arbitrary malicious
`Storage` implementation. The generic engine deactivates only the three error
classes above; a third-party store must obey the trait's failure contract
(`engine.rs:590–601`), including fail-stop handling, rather than return a tolerated
Stale/Invalid after a partially applied authority mutation. Read-only borrowed
views are not revoked by engine deactivation; their consumer must still honor
publication barriers. No failed adapter operation was found that re-enables
signing or permits an uncertain image to pass a later barrier.

For this adapter, an ambiguous failed checkpoint reduces to the existing formal
crash cuts: the old outcome is `Crash` without `Checkpoint`; the new outcome is
`Checkpoint` then `Crash`. Remaining halted in the same process produces no new
signatures/publications (stuttering in these observables) until reopen. This
reduction requires the fail-stop facts above. The Quint transition relation does
not independently prove that Rust errors obey them; the source audit supplies
that correspondence. A recoverable runtime that kept using its uncertain image
would not be covered by merely checking `Crash`.

### Callback/retention composition requirement

An escaped `BodyTag` can outlive a process. Its generation and the descriptor's
`next_generation` must be committed before exporting a validation/retry request;
merely increasing a volatile generation is insufficient across crash/recovery
and physical slot reuse. Observed barriers include `core.rs:748–781` (`periodic`
fences before `sink.retry`) and `engine.rs:1599–1601` (completed proposal fences before
retained headers/tags can escape). Countdown-only dirt may remain unflushed only
because `write_progress_descriptor` proves it changes no authority/reference/
generation fields. The durability model does not itself model tags or ABA; the
separate retention model must compose with this barrier, not assume globally
monotone RAM-only generations. This audit does not claim every runtime callback
path is a machine-checked refinement of either model.

### Bridge to an atomic vote/lock agreement kernel

A kernel that changes `pc` and the lock atomically cannot literally interpret
`pc` as only signatures whose cryptographic call has already returned: the
concrete durable lock/PC intent can exist before that call. A useful conservative
projection uses a monotone ghost **AuthorizedVotes**: add each irrevocably
committed semantic vote intent at its durable barrier; actually produced correct
signatures are a subset. Treat those authorizations as potential correct votes
in the agreement kernel. This permits more evidence than the real execution,
which is safe for a safety overapproximation; it is not permission for network
admission to trust unsigned records.

The required linearization conditions are:

* A buffered descriptor mutation is a prepared microstep, not a kernel PC/lock
  event. Successful full-image flush publishes the lock, PC intent and supporting
  VC/body references together. In eager mode the same publication occurs when
  the descriptor mutation commits.
* For a signing participant, a new nonnil lock has the matching same-round PC
  intent, and the concrete control flow fences it before clearing that intent
  on retirement. `core.rs:676–714` commits the descriptor and immediately calls
  `materialize(Precommit)`; `engine.rs:1193–1197` fences before the signer. These are
  synchronous calls, with no round-entry/INIT interleaving inside that path.
  An observer can lock without a signing intent and must not be projected as a
  correct voting identity in such a kernel.
* Every actual correct signature is authorized at its semantic key before
  production; authorization history cannot change value at that key, even if
  signature production never occurs. Actual received signatures and polkas
  remain a subset of the kernel's permitted ghost evidence.
* Round/height retirement changes the committed projection monotonically;
  prepared work stutters. A pre-commit crash stutters; a post-commit crash reloads
  that committed projection. Ambiguous commit failure takes old or new
  projection with no further signatures until reload.

**The current durability model is not that refinement proof.** It intentionally
allows a broader schedule: `SetIntent(1,1); NextRound; Checkpoint` can commit an
older lock after clearing its current intent, without ever signing or committing
that intent separately. This is safe for the model's signature-based `Safety`,
but would not establish a kernel `lock_origin` property from a history that only
collects *current* committed intents. A bridge must retain the concrete ordering
above (or explicitly model pending authority and a multistep kernel projection).
Do not silently infer that refinement from the proved signature theorem.

`durability2-authority.qnt` makes this narrower operational bridge explicit:
`authority` grows only at complete checkpoint; `ReadyToRetire` compares pending
intents against the durable image (never ghost history, no safety outcome in a
guard). It checks no-equivocation of authorizations, signature inclusion, and
durable lock origin; it retains prepared volatile steps and crash cuts. Its
complete base/preservation/implication induction **passes** for two heights,
two rounds, two kinds and nil plus two nonnil values (see DURABILITY.md and
`results/durability2-authority-induction.log`). Six deterministic tests pass,
including a reachable durable lock/authorization with an empty actual `signed`
set, identical recovery re-signing, a prepared crash, and round/height retirement
that forgets bounded current intents while retaining ghost authority history.
An isolated negative control deliberately bypasses the sequencing fence and
reaches a durable lock with no origin in `authority`, while broad signature
`Safety` remains true. This is still not a complete Rust-to-agreement refinement:
polka justification, roster and received evidence are outside this durability-only
model.

## Supporting tests already in the repository

`tests/durable.rs` names all-acknowledged-write reopen tests, failed-replace
old-or-new/no-double-sign tests, corruption and forged-length tests, and failed
configuration-publication tests. They use a local simulated `Disk`, not physical
power cuts. This investigation inspected those tests; their prior result is not
a fresh execution result here. No full Rust suite was run for this audit.

## Remaining boundary

No source defect was demonstrated by this audit. The proof does not validate
filesystem and device semantics (file sync, rename, in-place writes), identity-key provisioning, exclusive
writer deployment, snapshots/backups/operator rollback policy, process/compiler
correctness, or the entirety of runtime host publication. A backend satisfying
only per-row atomicity, or a restore of an acknowledged stale signer image,
would violate the stated contract even if its checksums remain valid.
