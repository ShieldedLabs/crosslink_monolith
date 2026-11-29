# D28 host-state and signing-authority implementation audit

## Result and scope

**The fixed-host premises are not established by the current host in every ordinary
path.** Static inspection identified (1) a stale read-view/live stake-view mismatch
across normal depth finalization, and (2) acceptance of an ephemeral state database
for an otherwise active, persistent finalizer identity. Neither is a reproduced
fork or equivocation. No production Rust, network, transport implementation, live
node, database, or deployment was changed or exercised.

This LOCAL source audit supplements `COMPOSITION.md`, not the fixed-height quorum
proof. Production source matches baseline `e1ccfcd53`; the worktree started at
formal-only commit `aca13325d3cffdd2ee2edc8ed91760b6d3cada8d`. Source pins and
read-only check results are in `results/host-audit-source.sha256` and
`results/host-audit-checks.log`. References below use that baseline. `BFT` means
`zebra-crosslink/zebra-state/src/new_network/bft.rs`; other Zebra paths are beneath
`zebra-crosslink/zebra-state/src/` unless stated otherwise.

### Ranked findings

| Rank / classification | Observed fact | Safety qualification |
|---|---|---|
| 1 — **Genuine host consistency failure, source-level** | A successful depth-finalizing commit can leave `ReadState` advertising a pruned side-chain snapshot while `stakes_at` reads only the writer's newer state. Missing aggregate becomes the ghost roster. | Ordinary current control flow violates the implied “known snapshot has its corresponding stakes” precondition. Applying a next decision during that interval additionally needs a valid certificate/body for that snapshot. No complete consensus fork was constructed or proved. |
| 2 — **Concrete configuration hardening failure** | Ephemeral state gets a new signing database while the default/configured finalizer identity survives; startup does not force observation or refuse signing. | If that identity is in the active roster, it is a signer, not merely an observer. Restart can lose its authority history. This is incompatible with the durable-authority theorem, not observed conflicting signatures. Default persistent-state operation is not implicated by this configuration alone. |
| 3 — **Contract / proof gap** | One BFT task and one RocksDB directory do not provide exclusive authority for the physical key across independent engines, stores, protocols, or deployments. | Raw signers and the legacy engine are not mediated by a common authority service. Correct operation needs key/scope ownership beyond Rust ownership of one `Engine`. |
| 4 — **Hardening / remaining proof gap** | `None` and `Some(empty)` are collapsed; there is no automatic stake census in the reviewed format-upgrade path. | The current ordinary write/replay paths otherwise maintain aggregate rows. Historical pre-atomic writes are real, but their old format alone does not establish a supported migration to today's format. |

## 1. Current ordinary pruning can split the two host views

This finding does **not** require arbitrary database corruption, a torn batch,
manual state deletion, malicious input, simultaneous host writers, or rollback.
The inconsistency is between two correctly maintained but differently aged views.

### Source control flow

1. `service/write.rs:387–391` contextually commits a block to the writer's
   `NonFinalizedState`. `:412–419` then calls `update_latest_chain_channels`.
   That helper publishes **a clone** of the state (`:105–106`).
2. Only **after** that publication, `:421–436` depth-finalizes excess blocks.
   `NonFinalizedState::finalize`, `service/non_finalized_state.rs:332–386`,
   pops the best chain's root and drops every side chain with a different root
   (`:359–365`). `Arc::make_mut` on retained chains (`:343–351,370–374`) keeps
   previously published clones unchanged. `Chain`/`ChainInner` own their data;
   this is not a shared mutable aggregate vector.
3. There is no unconditional post-finalization publication in `handle_commit`
   (`service/write.rs:438–459`). `crosslink_update_fin` does not guarantee one:
   it returns for no candidate (`:281–283`) or a candidate at/below existing
   `fin` (`:285–307`). A best chain still citing an already-finalized BFT
   snapshot is an ordinary case of the latter. Its candidate depends on the
   best tip's pointer, not merely on another BFT decision being available
   (`new_network/fin.rs:146–189`).
4. `ReadStateService::known_block` consults the **published clone**, then the DB
   (`service.rs:551–554,780–783`). Side-chain blocks count as known
   (`service/read/find.rs:159–181`). The just-pruned side chain can therefore
   still be known in this read view even though it no longer exists in the
   writer and was not written to the finalized DB.
5. BFT admission checks snapshot availability with that read view
   (`BFT:2808–2816`; live block rules also use it at `:2602–2607`). Later in the
   same call it reads the snapshot height from `ReadState` (`:2975–2978`) but
   gets the stakes from the **current writer plus DB** (`:2979,1736–1741`).
   Neither lookup has an aggregate for the removed branch. `unwrap_or_default`
   turns this absence into empty stakes.
6. `apply_decision` carries the previous roster on empty (`BFT:1664–1690`) and
   stores that derived next roster in the new tip (`:1697–1711`). Successful
   decision persistence publishes the tip (`:3006–3007`). Runtime's
   same-height fence cannot detect the error: it compares configurations
   supplied by this host, not the same snapshot's independently correct stakes.

The stale interval is usable by **ordinary host calls**, not just a theoretical
concurrent reader. `new_network.rs:4625–4627` directly calls `handle_commit`;
`:4699` calls `feed_ready_decisions` after the commit pass. Between queued blocks
it also drains BFT requests and feeds decisions (`:4446–4452`), and the next loop
begins with the same operations (`:2581–2584`). No intervening publish is required.

### Why the existing guards do not establish the missing premise

* The pre-finalization BFT-drop guard protects the **already decided** snapshot.
  It returns if that snapshot is already finalized (`service/write.rs:230–240`).
  It does not protect every possible next snapshot on a competing branch.
* A fixed parent whose snapshot is a common finalized ancestor does not prevent
  the next decision from naming a descendant on the later-pruned side branch.
  Linearity is checked against the same cached state (`BFT:2631–2650`;
  `service.rs:568–604`). It is not a current-writer availability check.
* Strict-era Tail Confirmation also uses the cached snapshot's ancestry:
  `BFT:788–797` calls `ReadState::any_chain_block_header`, which searches the
  same published chains (`service.rs:626–637`). Correct headers on the removed
  branch need not fail this objective check just because the writer pruned it.
* Full read/write serialization on the sync thread does not repair an old
  published clone. The two reads are sequential, but they observe different
  versions of the host state.

**Exact consequence established by inspection:** known-snapshot admission need
not imply that `stakes_at` can retrieve that snapshot's aggregate. If a properly
admitted next decision names such a snapshot before republishing, the host uses
the ghost rule for *unavailable* rather than *known-empty* stake state. If the true
nonempty aggregate differs from the previous roster, this host's successor
configuration differs from a host retaining that same snapshot. This is a
configuration-derivation failure, not a counterexample to fixed-config D28.

**Not established:** a full reachable multi-node execution producing conflicting
certificates, the probability/duration of the interval, or a deployed occurrence.
No payload, packet sequence, exploit harness, or reproduction was made. The
certificate/body conditions above are qualifications, not assumed proof of a fork.

**Remediation direction:** publish a coherent post-pruning state before subsequent
BFT work; obtain block availability, height, ancestry and stake state from one
consistent authority/snapshot; preserve `Option`/error at `stakes_at` and refuse or
park next-config publication on `None`. Apply ghost carry-forward only to
positively established `Some(empty)`. A node that truly cannot adopt the decided
snapshot must use its specified BFT-drop/recovery policy, not silently substitute
weights. Merely adding a runtime config hash comparison does not repair the host.

## 2. Effective signing authority and ordinary startup

### What the ordinary persistent node does enforce

* There is one `BftRunner` in the ordinary sync loop
  (`new_network.rs:2489`). `spawn_tenderlink` consumes `self.launch.take()`
  (`BFT:3288`); later ticks do not manufacture another launch.
* `D28BlockStore` is not `Clone`, but owns a cloneable `ZebraDb` handle
  (`BFT:1868–1881`). Root and changed body regions commit in one synced batch
  (`service/finalized_state/zebra_db/bft.rs:192–207`). Identity is checked on
  load (`BFT:1906–1937`), including rejection of orphan bodies/malformed state.
* A normal primary uses RocksDB's directory-level ownership
  (`service/finalized_state/disk_db.rs:1072–1080`;
  `config.rs:269–286` documents the lock). This is not a physical-key lock.
* The core checks intent/lock durability before signing (`tenderlink/src/d28.rs:
  1193–1197,1567–1570`), deactivates on storage/corrupt/exhaustion failures
  (`:984–1012`), and runtime propagates those failures rather than retrying a
  mixed working image (`tenderlink/src/d28/runtime.rs:1688–1695,1863–1875`).
  The task logs and ends on error (`BFT:3392–3396`); there is no automatic
  fail-open fresh-engine restart in this path.
* Runtime waits while saved signing height exceeds the reconstructed host height,
  checks restored same-height configuration, and recovers existing descriptors
  rather than booting them fresh (`runtime.rs:1762–1792`).
* No ordinary in-process BFT-prefix rewind was found. `apply_decision` asserts
  append height and parent linkage (`BFT:1648–1652`); `HeldBlocks::push` only
  evicts old in-memory bodies while preserving logical length (`:222–228`).
  `publish_tip` refuses lower or equal heights (`:1580–1588`). Restart can
  reconstruct a shorter prefix, but the saved-height wait above prevents that
  alone from becoming fresh signing authority. These are source checks, not a
  proof that arbitrary callers of the public chain lock obey the contract.
* Emission-mode changes only change output policy (`d28.rs:939–944`). Recovery
  chooses that policy before replay (`core.rs:903–918`); changing Guided versus
  Reference does not reset the authority image.

### Ephemeral state is not fenced from active signing

`config.rs:106–118,303–305` explicitly permits ephemeral state and selects a new
temporary DB. It deliberately does not restore nonfinalized backups
(`:316–320`). Shutdown removes the ephemeral database
(`service/finalized_state/disk_db.rs:1726–1747`).

In contrast, `zebra-crosslink/zebrad/src/commands/start.rs:327–349` reads or creates
`secret.seed` under **configured cache_dir**, with no ephemeral branch. The same
file or explicit seed produces the same finalizer key (`:682–699`), which is
always put in `BftLaunch`. The spawn guards (`BFT:3264–3330`) require nonempty
roster, non-dropped BFT, catch-up completion, shared transport, a DB, and no active
legacy WAL; none checks whether the DB survives the next startup.

This is not limited to test observers. `runtime.rs:420–427` builds the actual
active-prefix roster. `Engine::attach` (`d28.rs:915–920`) and higher INIT
(`:1068–1074`) select the local signing seat by this derived public key. If the
key has positive stake and lies in that active prefix, it signs normally;
`usize::MAX` observation applies only when the key is absent. The normal
bootstrap/start-from-tip routes reach this same spawn (`BFT:3149,3257`).

Thus a real active identity can have a fresh authority store on its next ordinary
start while retaining the same key and namespace. Catch-up does not reconstruct
uncommitted signing choices from peer decisions. This does not prove that every
such restart repeats a height or equivocates, but it defeats the universal
nonrollback premise. **Fail closed for ephemeral active signers**, or provide a
separate persistent, identity/scope-bound authority store. A disposable observer
can remain a supported configuration. Default `ephemeral=false` is unchanged.

A related **operator-recovery guidance** problem is the built-in BFT-drop message
(`BFT:475–480`): it recommends deleting `db.path()` and resyncing. The D28 authority
rows live inside that DB, whereas `secret.seed` is outside it. Following that
instruction can therefore discard authority while preserving the key. This is
not an automatic prefix rewind and was not performed here. Recovery guidance
must preserve a separate signer store or permanently retire the identity; a
chain resync alone is not recovery of uncommitted signing choices.

### Key ownership beyond one instance and legacy compatibility

`Engine` owns a `SigningKey`, not an uncloneable key-global lease
(`d28.rs:885–925`; runtime itself clones it at `:1778,1784`). Public
`Vote::{sign,try_sign}` signs its caller's chosen semantic vote without consulting
any authority store (`d28.rs:276–306`). This is a low-level cryptographic API, not
a durable signing policy. Two independent stores do not become one authority just
because each satisfies `AtomicBlockStore`'s single-writer contract
(`tenderlink/src/d28/atomic.rs:25–50`). No ordinary duplicate launch in one node
was found; independent processes/stores remain a deployment contract.

The production host reviewed here has no legacy-versus-D28 runtime selector:
`:3393` launches D28. Forward migration rejects legacy WAL at or above the next
height (`BFT:3301–3306`). Old decided blocks remain readable. The public legacy
`entry_point` still exists (`tenderlink/src/lib.rs:3477–3506`) and takes independent
WAL callbacks/records; its vote output intentionally has the same chain signature
scope as D28 (`lib.rs:1230–1235,2190–2197`; `d28/chain.rs:17–34`). Its API is not a
reverse D28-image migration or a global ownership guard. Arbitrary binary
downgrades/custom adapters are not certified here. Coordinated handoff beyond all
old intents, or explicit state-preserving migration, remains necessary.

### Other signing uses and parallel network scopes

The node also retains a finalizer-key copy for its wallet
(`start.rs:692`; `wallet/src/lib.rs:5577–5582`). Reviewed uses are:

* Finalizer-address proof: fixed literal, `librustzcash/zcash_primitives/src/bft.rs:
  856–857,889–893`.
* Reward conversion: fixed tagged **86-byte** message, `bft.rs:988–1009`.
* D28 connection hello: domain-derived **32-byte** message,
  `tenderlink/src/d28/runtime.rs:788–799` (only this boundary, not STP internals).
* D28 proposal header: a digest incorporating `D28/prop/v1`, config, height and
  proposal content (`d28.rs:350–385`).

No chain-vote alias was found in those uses: chain PV/PC signs 76 bytes or those
bytes plus 32 namespace bytes; the distinct fixed-length messages differ, and
32-byte digest uses require cryptographic domain/collision assumptions. This is
not an exhaustive cross-protocol cryptographic proof or a key-isolation claim.

`namespace_for_bft_height` hashes slashforks plus the strict-upgrade branch ID,
**not** network magic, genesis, state path, port or process (`BFT:827–854`). D28
chain PV/PC also omit the full Config hash (`d28/chain.rs:1–7`). Independent
networks/test deployments reusing one physical key and identical namespace rules
therefore do not automatically have disjoint signing authority. Require distinct
keys or an explicitly distinct chain domain. A different DB lock, port or roster
weight vector is not a substitute. No cross-network traffic or replay was tested.

## 3. Aggregate maintenance, replay, repair and migration

| Path inspected | Result / exact limitation |
|---|---|
| Fresh nonfinalized commit | `Chain::push` completes state update before block insertion (`chain.rs:464–471`); the update appends one aggregate (`:2247–2256`). Failure discards the candidate chain. |
| Ordinary fork/reorg | `Chain::fork` clones and pops tips (`:588–602`); tip reversion pops the aggregate (`:2351–2357`). Lookup indexes from current root (`:681–685`). No aggregate-only removal in a retained chain was found. |
| Root finalization | `pop_root` removes the matching first aggregate (`:499–518`). Finalized commit stages block, bond state and aggregate in one batch (`finalized_state/zebra_db/block.rs:653,688–701`), written at `:567–588`. This does not fix the stale-reader mismatch in section 1. |
| Nonfinalized backup/restore | Backup stores block data, not an aggregate vector (`non_finalized_state/backup.rs:200–223`). Production restore runs normal contextual commit (`:34–68`), recomputing aggregates. Bad/old files are skipped for resync (`:235–246,305–335`); disabled/lost backup is missing block state, not a fabricated empty row. |
| BFT startup replay | `restore`/`feed_stored` stops or waits at a missing snapshot (`BFT:3021–3030,3074–3094,2109–2133`). Saved D28 height ahead of restored chain waits in runtime. `Source::Stored` intentionally trusts local decision rows, not a fresh authentication proof (`:2715–2724`). |
| Dropped-BFT replay | `load_dropped_chain` can carry old roster where snapshots are gone (`BFT:3103–3125`), but `restore` calls `stop_bft` and returns (`:3061–3071`). This route is not evidence of resumed active signing. |
| Stake repair | `service/stake_fixup.rs:81–90` detects absent rows; replay verifies all existing rows and refuses mismatches (`:202–237`), then fills only missing rows (`:245–260`). It is an explicit offline operator command, not an automatic startup invariant. Existing empty rows are not silently replaced. |
| Format changes | The complete reviewed upgrade registry (`disk_format/upgrade.rs:92–135`) contains no aggregate backfill/census. DB open creates missing CFs and launches format work (`zebra_db.rs:163–198`; `disk_db.rs:1364–1365`). This absence alone does not show an ordinary current-format missing aggregate. |

Historical evidence is qualified: commit
`2b18ce30f513071b711cbcea2006776575290178` (2026-08-11) moved aggregation from a
second post-block write into the block batch. Its parent had that actual two-write
window (`service/finalized_state.rs`, removed section in that commit). The repair
command was added by `82c5ab383320bbcefffc747217d3381a0fce9bf6`. But the old schema
was 27.1; current schema is 31.6 (`constants.rs:61,106`). Format 31 deliberately
requires resync (`constants.rs:88–97`), and current major-reuse logic only allows
listed reusable upgrades (`disk_db.rs:1227–1245`). **Do not call old pre-atomic
rows a demonstrated supported migration into current D28.** Old backups/custom
resync/rollback procedures still need an explicit policy. The current pruning
mismatch is independent of that historical issue.

## 4. Application Pass and retained validity

For a **fixed agreed non-genesis BFT parent**, fixed network/schedule, canonical
blocks and collision-free IDs, the reviewed validation rules are predominantly
objective: parent link/height/certificate (`BFT:2425–2465`), version and exact
schedule (`:2468–2553`), tail linkage/PoW and snapshot-relative difficulty
(`:2555–2628`), and parent-snapshot ancestry (`:2631–2653`). They do not require
that a proposal remain on this node's mutable best PoW chain. A best-chain change
can remove local availability without falsifying the previously checked immutable
header/ancestry facts. Keeping a Valid latch is therefore **not by itself** an
external-validity defect. The host revalidates a live decision and parks a lost
snapshot (`BFT:2831–2881`); the stale view in section 1 can hide that loss.

Separate trust cases remain: already-decided blocks return Pass from the trusted
chain index (`:2405–2408`); bootstrap genesis is derived from the node's chain
(`:2411–2422`); stored replay skips crypto/block rules; explicit legacy imports
can omit quorum (`:2696–2701`). Those paths do not independently establish an
authenticated initial prefix. Strict D28 agreement cannot certify arbitrary
legacy/import histories. Same-height runtime fences compare Config, not
`HostTip.block_id` (`runtime.rs:758–779,1749–1755`), so immutable host parent
adoption remains a contract. This audit found no ordinary same-height parent
replacement in the reviewed single-writer path.

## Verification boundary

This is a manually checked source/control-flow audit, not a Rust refinement
proof, state-space proof, or runtime reproduction. No new model repeats the
existing quorum/retention/durability checks. Source hashes, the production-baseline
diff, and the relevant local commit history were checked; no Rust suite or heavy
build was run. Check the retained source pins from repository root with:

```sh
sha256sum -c tenderlink/formal/results/host-audit-source.sha256
```

Remaining obligations include actual backend/device durability, unforgeability,
nonrollback of acknowledged signer images, correct trusted-prefix admission,
complete deterministic staking replay, and whole-system key/scope ownership.
Failure of any is not a failure of the conditional fixed-height theorem; neither
is its proof evidence that these implementation obligations already hold.
