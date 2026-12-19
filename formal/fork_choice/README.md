# Fork choice and local finality

| Property | Human review | Question |
| --- | --- | --- |
| FC-S001 · F1 | [FinalizedPrefix][spec] | Does the selected chain contain fin? |
| FC-S002 · F2 | [BestChain](spec/BestChain.tla) | Did the node select the required tip? |
| FC-S003 · L1 | [LocalFinality](spec/LocalFinality.tla) | Did fin update correctly? |
| FC-S004 · L2 | [DurableFinality](spec/DurableFinality.tla) | Was fin durable before publication and recovered on restart? |
| FC-S005 · L3 | [InitialFinality](spec/InitialFinality.tla) | Did fin first appear at h2 and identify the selected chain's h1 block? |

## Finalized prefix

Start with [rule F1 in the draft ZIP][zip] and [the pass condition][spec]. The question is
whether the node can still reach its locally finalized block by walking back from its chosen
PoW tip. Compare block identities. Heights alone cannot distinguish siblings.

| Best chain, oldest first | Local fin | F1 | Reason |
| --- | --- | --- | --- |
| G, A, B, X | A | Pass | A is an ancestor of X. |
| G | G | Pass | Equality is allowed. |
| G, R, S | A | Fail | R and A have equal height but different identities. |

F1 is a condition on **one state**. It would permit moving fin back from B to A along the
same chain. F1 alone also permits keeping the same tip forever.

## Selection and finality updates

F2 and L1 compare consecutive states. For each admission, the model saves the previous best
tip, previous fin and incoming block in `last`. The checks read the resulting state. They
never call the model's `SwitchTo` or `Advance` operators.

- F2 restricts Zcash fork choice to eligible chains containing the old finalized hash, if
  defined. The model uses the current node's tie policy and reorganization limit. It switches
  only for strictly greater work and allows a reorganization of exactly the limit.
- L1 uses the selected tip even if F2 failed. On a tip change, the candidate is the earlier of
  the cited snapshot and the block sigma steps behind the tip. Both lie on the selected path
  by assumption. The old finalized hash must occur on the prefix ending at the candidate
  for an advance. L1 replay starts with the first already-defined marker. It checks the
  marker update only. Hazard reporting, activation and persistence are outside this check.

## Durable local finality

Review [the two L2 predicates](spec/DurableFinality.tla) against
[the draft ZIP][local-finality]. Each marker is an exact height and block hash.

- `StoredBeforeReport` applies when a reader can observe the cache and again when the watch
  channel publishes a value. Each value must already be durable.
- `KeptAcrossRestart` compares each startup read with the last committed marker. If a write
  succeeds and the node stops before reporting it, the next process must recover that write.

[FinStorage](models/FinStorage.tla) explores two successive advances, failed writes, separate
cache and watch publications, and restarts between any two steps. The write is atomic. A crash
during it can leave either the previous marker or the new one. The five negative controls
publish too early, omit the sync, publish after an error, notify a sibling or forget the row.
L1 checks the decision to advance separately.

### Capture and replay L2

Set `FIN_TRACE` to a fresh file path before starting a node. Use that path again on restart
with the same database. Each process appends a sequence starting with `1 Load`. The first read
establishes the baseline. Later reads are checked against the preceding process's writes.
Each row contains a sequence number, event and `height:hash`, or `-` for an empty initial row.

| Event | Observation |
| --- | --- |
| Load | Startup read of the marker row |
| Written | An ordinary write returned successfully |
| Synced | A synchronous write returned successfully |
| Failed | The write returned an error |
| Cache | Marker available through the in-memory cache |
| Notify | Marker available to watch subscribers |

```sh
python3 -B formal/fork_choice/traces/replay.py "$FIN_TRACE" --rule L2
```

[StorageReplay](traces/StorageReplay.tla) credits only a confirmed sync as durable. Adding
`--process-only` credits ordinary writes too, assuming the operating system survives. A
process restart can recover data from the OS cache even if a machine failure could lose it.
Neither run cuts power or checks underlying hardware. Tracing assumes complete observations.
Sequence gaps and partial lines are rejected, but a missing tail cannot always be detected.

The [trace contract](traces/storage_contract.py) checks the binary scenario against the
independent harness log. Three snapshots advance fin. An abort and a normal process exit
each start a fresh process on the same database. Both must expose the last marker again.

## Local finality at activation

Read [L3][local-finality] and [Activation stages][activation] together. On a network that
builds BFT from the PoW chain, h1 selects the roster and h2 triggers local finality.
For example, with h1 = 1 and h2 = 3, take the following best chains in order.

| Best chain | Required fin | Reason |
| --- | --- | --- |
| G, A, B | Unset | The best height is still below h2. |
| G, A, B, C | A | C reaches h2. Its ancestor at h1 is A. |
| G, A, B, D | A | Replacing C at h2 preserves the initial marker. |

The [model](models/Activation.tla) also explores a history where the roster block is X.
[InitialFinality](spec/InitialFinality.tla) compares exact block identities. The first marker
is due even when the activation block has a null fat pointer, as the ZIP requires at h2.

The [binary scenario][bootstrap-scene] named `crosslink_bft_round_decides_the_nodes_proposal`
uses a chain-derived roster at height 10 and activates at 111. The [contract][contract] reads
both heights from the harness's `SET_PARAMS` instruction and matches each admitted edge.
[Replay][adapter] follows parent links to track the h1 ancestor separately for each branch.
[TLC](traces/ActivationReplay.tla) checks the selected tip and its marker starting at genesis.
An unset marker is an observation, including at activation.

For a complete version 2 writer capture from a `FromChain` network, supply its configured
heights. Replace 10 and 111 with the actual values outside this test.

```sh
python3 -B formal/fork_choice/traces/replay.py "$FORK_TRACE" --rule L3 --heights 10 111
```

The selected tip must reach h2. Replay stops before the first selected tip citing a TFC,
where L1 may advance the marker. L2 checks durability separately. To review whether the
node skips L1 before h2, follow `crosslink_update_fin` to [ensure_initial_fin][initial].
An unset marker alone cannot tell whether a call had no effect. On startup,
[restore_crosslink_fin][restore] loads the persisted marker before checking activation.
Networks with externally supplied BFT have no h2 and are outside this check.

## Scope of the fork choice model

[The model][model] starts after activation, with fin defined. G stands for the shared prefix up
to that point. Each step receives one eligible block whose parent is already known. The tree
fixes the work added by each block and the snapshot its certificate names. A dash means no
pointer. The model treats the certificates and their ancestry as valid inputs. It omits block
validation, voting, miners, missing data, pruning, persistence and restarts.

Candidate P-111 asks whether a BFT decision alone can override fork choice. The model and
writer replay observe block admissions. Neither checks a decision arriving on its own.

TLC explores every parent-first arrival order on this tree. TLC merges histories that
agree on the known blocks, selected tip, fin and last transition. Each step covers selection
and the local finality update. Intermediate Rust writes are outside this boundary.

```text
G -- A -- B -- C -- D -- E
|    |    +--- X -- Y -- Z
|    +--- U -- V -- W
+--- R -- S -- T
```

1. **Select a tip.** The model compares cumulative work and the height of the common ancestor
   against the finality and reorganization limits. A tie keeps the incumbent.
2. **Update fin.** L1 looks at the snapshot named by the selected tip and the block two
   steps behind that tip. Their common ancestor can advance fin. A missing pointer or
   an older candidate leaves fin unchanged.
3. **Check F1.** The model independently builds the root-to-tip path by following parents.
   The specification checks membership on this path without consulting work or fork choice.

The [runner][runner] requires the following examples to occur in the reachable state dumps.
They guard against passing simply because the model never advances fin or never reorganizes.

- E arrives first and finalizes B. Z has more work but cites an older snapshot A. Switching
  to Z rolls back three blocks to B. A five-block limit allows the switch and fin stays B.
  A two-block limit keeps E. If Z wins first, fin can instead be A with the same blocks seen.
- W has more work than E but forks at A. Once E has finalized B, W cannot displace it.
- With just G, A, B, C, R and S seen, switching from C to S depends on the reorg limit.

## Negative controls

Each fault must produce a TLC counterexample to its specific invariant. A failed command,
malformed model or violation of a different invariant cannot satisfy this check. The F1
examples below also exercise the ancestry check in F2 and the losing-branch check in L1.

| Configuration | Deliberate fault | Example arrival order after G |
| --- | --- | --- |
| HeightOnly | Compare tip height to fin instead of fork height. | A, B, X, R, S |
| SideChain | Let a losing block update fin. | A, B, R, S, X |

Both orders can finish with best S and fin A. In the first, X finalized A before the switch.
In the second, S already won when X arrived. The counterexamples concern deliberately
modified models. F2 also tests switching on ties and ignoring a winning arrival. L1 tests
ignoring an advance. For commands and result locations see [Run locally][run].

## Rust observation points

| Observation | Implementation |
| --- | --- |
| Prefer more work and keep the incumbent on a tie | [insert_with][order] |
| Read the selected non-finalized chain | [best_chain][best] |
| Calculate the candidate from a tip and its certificate | [chain_candidate][candidate] |
| Check ancestry and advance the finalized prefix | [crosslink_update_fin][update] |
| Prune branches that exclude the block | [crosslink_finalize][prune] |
| Store and announce the local marker | [advance][advance] |
| Publish the selected tip | [Writer][publish] |

The [equal-work test][tie] checks that the first eligible tip stays selected in both hash
orders and through a restart. In the benign reorganization scenario the competing fork must
first tie, then overtake the incumbent. Checking every admission catches an early switch
even when the terminal tip is correct.

## Trace contract

The opt-in [recorder] reads state on the sync writer thread. It records an initial observation
after the BFT runner has restored fin. For each successful `handle_commit`, it takes the tip
that will be passed to the chain channels and the marker after `crosslink_update_fin`.
Finalization can move a selected tip into the database, so the tip identity is captured before
pruning. An empty in-memory chain alone cannot establish that there is no tip.

The capture covers the writer's completed decisions. The inner publication during
`handle_crosslink_finalize`, concurrent readers, startup before restoration, checkpoint imports
and failed admissions are outside that boundary. A rejected block leaves no commit row.
Trace I/O is synchronous and can affect timing. Use for bounded diagnostic captures.

Each row begins with a consecutive sequence number. Hashes are 64 lowercase hex digits.
A field ending in H gives the height of the following block.

```text
ForkChoice 2
1 Initial bestH best finH fin [ancestors...]
2 Commit childH child parent bestH best finH fin [ancestors...] | work limit sigma snapshot
```

- A single dash replaces the marker and its ancestors before fin is defined.
- The admitted child can differ from best. The child and parent describe an actual input edge.
- Work is the admitted block's individual contribution. The last field is the raw snapshot
  hash, `-` for a null pointer or `?` for an unresolved pointer. L1 requires the selected tip's
  snapshot to resolve when a pointer is present. Snapshot resolution is shared with the node.
- Ancestors run from the parent of best down to the height of fin. On an extension the
  recorder can stop at an already recorded tip. It reads missing links by hash from the
  selected in-memory chain or the database. It never fills in a link using the expected fin.
- The [adapter] checks sequence numbers, hashes, heights and parent consistency. It rebuilds
  each suffix oldest first. Missing links, incomplete lines and disappearing markers are
  evidence errors. F1 requires a defined marker. A conflicting path reaches [TLC][replay].
- F1 also accepts older `FC-S001 1` traces without the additional inputs. F2 and L1 require
  version 2 and all admissions starting at genesis. [Transition replay](traces/TransitionReplay.tla)
  rebuilds paths from raw parent edges. Python sums integer work exactly and maps each pair
  of totals to ordered ranks for TLC, preserving ties even beyond TLC's integer range.
  The checks assume successful admission implies eligibility. They cannot catch a valid
  chain wrongly rejected before the probe.
- Replay checks only the recorded prefix.
  There is no end-of-run guarantee for a standalone capture. Check node logs for recorder
  errors. A missing final row cannot be detected from sequence numbers alone.

### Capture and replay

The node includes the recorder in every build. To enable recording, set `FORK_TRACE` to a fresh
absolute file path for each run. Run these commands from the repository root.

```sh
cargo build --locked --manifest-path zebra-crosslink/Cargo.toml -p zebrad
capture=$(mktemp -d)
FORK_TRACE="$capture/writer.trace" zebra-crosslink/target/debug/zebrad start
# Stop the node before replay. Select F1, F2 or L1.
python3 -B formal/fork_choice/traces/replay.py "$capture/writer.trace" --rule F2
```

### Independent checks

The three existing [binary scenarios][scenes] exercise advancing the candidate, switching
above fin and refusing a fork below fin. Each checks the exact final tip and marker through
the node's test API. The [contract] matches the trace against the harness's successful block
loads in order, excluding deferred or rejected blocks and deduplicating a repeated setup
block. It compares both terminal identities and checks that the recorded snapshot hashes occur
among the harness's loaded certificates. It does not independently map each pointer to its TFC.

[Mutations][mutations] compile a standalone copy of the Rust recorder and its test. They corrupt
the selected tip, finalized marker, work and cited snapshot in separate runs. Each must
fail the expected row comparison after the unmodified test passes. These mutations test the
instrumentation. The model faults above test the fork-choice and finality rules.

[recorder]: ../../zebra-crosslink/network-trace/src/fork.rs
[adapter]: traces/replay.py
[replay]: traces/WriterReplay.tla
[contract]: traces/contract.py
[mutations]: mutations.py
[scenes]: ../../zebra-crosslink/zebrad/tests/crosslink.rs#L4619
[bootstrap-scene]: ../../zebra-crosslink/zebrad/tests/crosslink.rs#L5669
[zip]: https://shieldedlabs.github.io/crosslink_book/zips/draft-shieldedlabs-crosslink-finality.html#best-chain
[local-finality]: https://shieldedlabs.github.io/crosslink_book/zips/draft-shieldedlabs-crosslink-finality.html#local-finality
[activation]: https://shieldedlabs.github.io/crosslink_book/zips/draft-shieldedlabs-crosslink-finality.html#activation-stages
[spec]: spec/FinalizedPrefix.tla
[model]: models/ForkChoice.tla
[runner]: check.py
[run]: ../README.md#run-locally
[order]: ../../zebra-crosslink/zebra-state/src/service/non_finalized_state.rs#L285
[best]: ../../zebra-crosslink/zebra-state/src/service/non_finalized_state.rs#L859
[candidate]: ../../zebra-crosslink/zebra-state/src/new_network/fin.rs#L147
[restore]: ../../zebra-crosslink/zebra-state/src/service/write.rs#L292
[initial]: ../../zebra-crosslink/zebra-state/src/service/write.rs#L304
[update]: ../../zebra-crosslink/zebra-state/src/service/write.rs#L331
[prune]: ../../zebra-crosslink/zebra-state/src/service/non_finalized_state.rs#L395
[advance]: ../../zebra-crosslink/zebra-state/src/new_network/fin.rs#L54
[publish]: ../../zebra-crosslink/zebra-state/src/service/write.rs#L551
[tie]: ../../zebra-crosslink/zebrad/tests/crosslink.rs#L3535
