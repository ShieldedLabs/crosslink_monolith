# Independent challenge of the D28 host findings

## Verdict and scope

**The stale-view finding was not falsified by the reviewed source guards.** The
mechanism is supported. It is a host precondition failure, **not a reproduced
consensus fork or conflicting signature**. In particular, obtaining an admissible certified next
decision in the stale interval remains an explicit condition, not an observed
execution. The fixed-configuration D28 theorem is not refuted.

This source-only review independently followed the paths described in the other
worktree's `HOST_AUDIT.md`, read on 2026-11-29. No production changes, nodes,
keys, databases, transport runs, builds, or formal-engine runs were made.
Production baseline is `e1ccfcd53507d9a4cfec60eea120335f06fe2b9b`;
review worktree started at `e148a84909b5275b343b2880f9d061b48070697f`.
`results/host-review-source.sha256` pins the inspected sources;
`results/host-review-checks.log` records the observed baseline comparison.

Paths abbreviated below: `ZS = zebra-crosslink/zebra-state/src`,
`BFT = ZS/new_network/bft.rs`, `START = zebra-crosslink/zebrad/src/commands/start.rs`.
Line references are to the pinned baseline, not to the other audit's prose.

## 1. Snapshot availability versus aggregate availability

### Independently verified facts

1. **Publication precedes pruning.** `ZS/service/write.rs:387–391` completes the
   nonfinalized commit, `:414–419` publishes, and only `:421–436` performs the
   depth-finalization loop. Publication is `send(non_finalized_state.clone())`
   (`:85–106`). There is no unconditional publication after that loop (`:439–459`).
2. **This is a real old value, not a live shared chain set.**
   `ZS/service/non_finalized_state.rs:107–120` clones its `BTreeSet<Arc<Chain>>`.
   `finalize` takes the writer's set, uses `Arc::make_mut`, and drops chains whose
   root differs from the chosen root (`:332–379`). `Chain` owns a cloneable
   `ChainInner`, including its block/hash maps and aggregate vector
   (`ZS/service/non_finalized_state/chain.rs:59–67,120–128,169–172`). Dropping the
   writer's reference does not remove the published clone's side chain.
3. **Finalization does not secretly republish that watch channel.** The contextual
   branch of `commit_finalized_direct` prepares the finalized block and writes it
   (`ZS/service/finalized_state.rs:448–510`); it does not own or send the
   nonfinalized-state channel. `crosslink_update_fin` may return without invoking
   `handle_crosslink_finalize`: no candidate or candidate at/below existing fin
   (`ZS/service/write.rs:281–288`). Candidate selection follows the best tip's
   own BFT pointer and its referenced snapshot (`ZS/new_network/fin.rs:146–189`).
4. **Read queries can still find the removed side chain.** `known_block` reads
   the published clone before the DB (`ZS/service.rs:551–554,780–783`);
   `ZS/service/read/find.rs:159–181` explicitly accepts side chains. Neither
   path rejects a cached side chain merely because the live finalized tip moved.
   WatchReceiver borrows/clones the last sent value; it does not refresh from
   the writer (`ZS/service/watch_receiver.rs:77–89,107–115`).
5. **Stake lookup uses a different authority.** `BFT:1736–1741` searches the
   writer's current chains and finalized DB, then erases `None` with
   `unwrap_or_default`. Chain lookup requires that hash still be in that chain
   (`ZS/service/non_finalized_state/chain.rs:681–685`); DB lookup is by the exact
   finalized hash (`ZS/service/finalized_state/zebra_db/delegation.rs:193–197`).
   A side block dropped rather than finalized is not saved by this DB fallback.
6. **The missing-versus-empty distinction matters.** Admission later takes height
   from `ReadState` and stakes from the writer (`BFT:2974–2987`). Empty stakes
   retain the old roster (`:1664–1690`); `:1697–1711` derives/stores the next
   configuration from it. Successful decision persistence publishes that tip
   (`:3006–3007`). A missing aggregate is not rejected at this boundary.

### Attempted guard closure

| Candidate blocker | Source result / exact limit |
|---|---|
| Pre-prune BFT-drop guard | It protects the **current decided** snapshot (`ZS/service/write.rs:230–255`), not all possible next snapshots. It immediately returns if that current snapshot is already in the finalized DB (`:238–240`). If the decided snapshot is on the incompatible branch being removed, this guard does block subsequent admission: `drop_bft` stops the task and `store_decision` refuses dropped BFT (`BFT:453–488,2677–2679`). Thus that particular case must not be used to support the finding. |
| Parent-snapshot Linearity | `BFT:2631–2650` checks ancestry using `ReadState`; `ZS/service.rs:568–604` searches its published chains. It blocks a snapshot on an incompatible branch **relative to the BFT parent**, but not a side-branch descendant of a common finalized parent snapshot. |
| Strict Tail Confirmation | Header count, linkage, PoW/filter checks remain real obligations (`BFT:2562–2615`). Strict-era required difficulty is derived through `any_chain_block_header` (`:788–797,2617–2628`), which searches those same published chains (`ZS/service.rs:626–637`). It does not establish live-writer aggregate availability. Tail bodies are explicitly not required (`BFT:2584–2590`). |
| Mandatory advance of the best chain's BFT pointer | `admit_fat_pointer` requires nonregression, minimum confirmation gap, snapshot ancestry, and strict-era certificate validity (`BFT:1181–1192,1197–1231,1267–1278`). It does not require the freshest possible pointer or impose a maximum gap. An old common-ancestor pointer is not invalid solely because PoW advances; hence a candidate at/below existing fin is not closed by this gate. |
| Live decision revalidation / parking | Revalidation is present (`BFT:2831–2881`), and actually missing snapshots park/refuse rather than guess. But its availability check is `ReadState::known_block` (`:2602–2607`), as is the explicit held-snapshot check (`:2808–2816`). The cached side chain can hide the live-writer loss. Certificates and other admission rules still have to pass; this review does not bypass them. |
| Single sync-thread serialization | No concurrent writer race is required. `ZS/new_network.rs:4625–4627` calls `handle_commit` directly; decision feeding occurs at `:4699`, and drain/feed occurs between blocks (`:4446–4452`). Drain dispatches requests directly (`:972–979`), including Validate/Decided (`BFT:2211–2232`). None of these operations first republishes the writer's pruned state. Sequential reads can therefore disagree in version. |
| Runtime same-height Config fence | It compares the host-provided configurations (`tenderlink/src/engine/runtime.rs:1749–1755`); it is not an independent stake calculation for the snapshot. |

**Conditional implication:** after a successful pruning commit with an incompatible
side chain and no later republish, cached knowledge of a snapshot on that removed
branch need not imply retrievable stakes in `stakes_at`. If a non-genesis next
decision with the requisite certificate/body is admitted in that interval, the
host substitutes ghost carry-forward for unavailable state. If the true aggregate
is nonempty and differs from the old roster, next-configuration derivation is
wrong. No reviewed guard repairs this discrepancy. A later PoW commit may close
the stale interval; that does not make the intervening reads coherent.

**Open evidence:** no complete reachable certified-decision history or multi-node
fork was constructed, no interval duration/frequency was measured, and no deployed
occurrence was observed. The ordinary local proposer selects its cached **best**
chain (`BFT:2305–2308`), so this review does not claim it necessarily originates a
proposal for the discarded side chain. The finding establishes an availability /
aggregate contract gap and its conditional consequence, not inevitable divergence.

## 2. Ephemeral state with a persistent active identity keeps its signing image

**Verified acceptance path.** `ZS/config.rs:248–253,303–305` generates a new
temporary database path in ephemeral mode, and `:316–320` disables nonfinalized
backup. Ephemeral is a read-write primary, not an observer mode: the actual open
rejects only the ephemeral-plus-read-only combination
(`ZS/service/finalized_state/disk_db.rs:1027–1038`). Graceful shutdown attempts to
delete the ephemeral DB (`:1726–1757`); even if a crash leaves its old directory,
the next `db_path` call selects a fresh directory.

Meanwhile `START:327–349` reads/creates `cache_dir/secret.seed` without an
ephemeral branch. `START:682–704` deterministically derives the default finalizer
key, or uses the explicit configured seed, and passes it to `BftLaunch`.
The cache-directory chain suffix is applied independently of ephemeral mode
(`zebra-crosslink/zebrad/src/config.rs:245–255`). Thus a stable cache directory /
explicit seed preserves the identity while the state is replaced.

D28's signing image is not in that database. It is the file `tenderlink_d28.img`
with its journal `tenderlink_d28.journal`, beside the seed and `tenderlink.wal`
under the WAL's lock (`ZS/new_network/signing_image.rs`). The same seed on a fresh or
ephemeral state finds the image, so a preserved active key keeps its signing
history. `signing_image::exists` counts either file as signing history, whatever it
holds (`BFT:2463`).

D28 starts only above the old WAL's highest record and above
`IMPORT_SIGNING_FLOOR`; below them it is held back, not refused, and `tick`
starts it once the decided chain passes them (`BFT:3515–3540`). The default and
the ephemeral setting are alike in this (`ZS/config.rs:355`).

**Recovery guidance.** `stop_bft` tells the operator to delete `db.path()` and
resync (`BFT:475–480`). The image is outside that directory, so this keeps the
signing history while the key seed stays. It is operator advice, not an automatic
rewind; no deletion/resync was performed in this review.

## 3. Physical-key and signing-scope exclusivity

The narrow guarantee is one ordinary host BFT task / one backend, not globally
exclusive authority over a physical signing key. `spawn_tenderlink` consumes
`self.launch.take()` (`BFT:3288`); the node's WAL lock covers the image beside it.
That does not lock a key across different seed directories. `AtomicBlockStore` specifies one writer **per store**
(`tenderlink/src/engine/atomic.rs:25–49`). Runtime clones the signing key
(`runtime.rs:1778,1784`), and public `Vote::try_sign` signs without an authority
store (`tenderlink/src/engine.rs:276–306`). These are API/deployment boundaries, not
evidence that the ordinary node launches two engines.

Scope separation is likewise conditional. Host namespace is a function of the
slashfork schedule, BFT height and strict-upgrade flag (`BFT:827–854`), not an
explicit network-genesis/process/store identifier. D28 chain PV/PC omits full
Config hash (`tenderlink/src/engine/chain.rs:1–7,17–34`) and uses the same namespace
signing helper as legacy PV/PC (`tenderlink/src/lib.rs:1230–1235,2186–2197`). The
legacy public entry point still accepts an independent key/WAL (`:3477–3505`);
the ordinary host launches D28 and fences forward legacy WAL
(`BFT:3301–3306,3393`). Do not infer safe concurrent legacy/D28 use, safe binary
downgrade, or disjoint authority merely from different ports/DBs/config weights.
No such deployment or cross-protocol replay was exercised.

## Minimal mitigations and observed checks

* Publish a coherent **post-prune** view before later BFT dispatch, and resolve
  snapshot availability, height, ancestry and aggregate from one coherent source.
  Preserve `None` through stake lookup and park/refuse on it; reserve ghost
  carry-forward for positively established `Some(empty)`.
* Keep the signing image beside the seed, outside the state, and never recommend
  deleting it while the key is retained.
* Require exclusive physical-key/signing-domain ownership across stores, engines
  and deployments; use distinct keys/domains where authority is independent.

Observed checks: production diff against the baseline returned zero; all retained
source SHA-256 pins verified; this documentation is whitespace-checked before
commit. Source inspection alone does not verify Rust refinement, device durability,
complete staking replay, cryptography, or the unresolved certified execution above.
