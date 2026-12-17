# FC-S001 · Finalized prefix preservation

Start with [rule F1 in the draft ZIP][zip] and [the pass condition][spec]. The question is
whether the node can still reach its locally finalized block by walking back from its chosen
PoW tip. Compare block identities. Heights alone cannot distinguish siblings.

| Best chain, oldest first | Local fin | F1 | Reason |
| --- | --- | --- | --- |
| G, A, B, X | A | Pass | A is an ancestor of X. |
| G | G | Pass | Equality is allowed. |
| G, R, S | A | Fail | R and A have equal height but different identities. |

F1 is a condition on **one state**. It would permit moving fin back from B to A along the
same chain. Checking for that regression needs a separate property comparing two states.
F1 alone also permits keeping the same tip forever.

## Scope of the model

[The model][model] starts after activation, with fin defined. G stands for the shared prefix up
to that point. Each step receives one eligible block whose parent is already known. The tree
fixes the work added by each block and the snapshot its certificate names. A dash means no
pointer. The model treats the certificates and their ancestry as valid inputs. It omits block
validation, voting, miners, missing data, pruning, persistence and restarts.

TLC explores every parent-first arrival order on this tree. Histories that reach the same
set of known blocks, best tip and fin share a state. One step includes the whole selection
and local finality update. This boundary leaves intermediate Rust observations open.

```text
G -- A -- B -- C -- D -- E
|    |    +--- X -- Y -- Z
|    +--- U -- V -- W
+--- R -- S -- T
```

1. **Select a tip.** F2 compares cumulative work and the height of the common ancestor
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

Each fault changes one model rule. Both must produce a TLC counterexample to F1. A failed
command, malformed model or violation of a different invariant cannot satisfy this check.

| Configuration | Deliberate fault | Example arrival order after G |
| --- | --- | --- |
| HeightOnly | Compare tip height to fin instead of fork height. | A, B, X, R, S |
| SideChain | Let a losing block update fin. | A, B, R, S, X |

Both orders can finish with best S and fin A. In the first, X finalized A before the switch.
In the second, S already won when X arrived. The counterexamples concern deliberately
modified models. For commands and result locations see [Run locally][run].

## Rust observation points

| Observation | Implementation |
| --- | --- |
| Order chains by work and then tip hash | [Chain::cmp][order] |
| Read the selected non-finalized chain | [best_chain][best] |
| Calculate the candidate from a tip and its certificate | [chain_candidate][candidate] |
| Check ancestry and advance the finalized prefix | [crosslink_update_fin][update] |
| Prune branches that exclude the block | [crosslink_finalize][prune] |
| Store and announce the local marker | [advance][advance] |
| Publish the selected tip | [Writer][publish] |

The ZIP and Zebra disagree about equal work. The [existing test][tie] expects the greater
hash in both arrival orders. Either choice can satisfy F1. Track this separately under F2.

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

```text
FC-S001 1
1 Initial bestHeight best finHeight fin [ancestors...]
2 Commit childHeight child parent bestHeight best finHeight fin [ancestors...]
```

- A single dash replaces the marker and its ancestors before fin is defined.
- The admitted child can differ from best. The child and parent describe an actual input edge.
- Ancestors run from the parent of best down to the height of fin. On an extension the
  recorder can stop at an already recorded tip. It reads missing links by hash from the
  selected in-memory chain or the database. It never fills in a link using the expected fin.
- The [adapter] checks sequence numbers, hashes, heights and parent consistency. It rebuilds
  each suffix oldest first. A missing link, an incomplete line, a disappearing marker or no
  defined marker at all is an evidence error. A complete conflicting path reaches [TLC][replay].
- The replay uses [the same F1 predicate][spec]. It checks only this finite prefix.
  There is no end-of-run guarantee for a standalone capture. Check node logs for recorder
  errors. A missing final row cannot be detected from sequence numbers alone.

### Capture and replay

From the repository root, build the node with the tracing feature. Give each run a fresh
absolute file path. Without `FORK_TRACE`, a tracing build does not create a capture.

```sh
cargo build --locked --manifest-path zebra-crosslink/Cargo.toml -p zebrad --features fork-trace
capture=$(mktemp -d)
FORK_TRACE="$capture/writer.trace" zebra-crosslink/target/debug/zebrad start
python3 -B formal/fork_choice/traces/replay.py "$capture/writer.trace"
```

### Independent checks

The three existing [binary scenarios][scenes] exercise advancing the candidate, switching
above fin and refusing a fork below fin. Each checks the exact final tip and marker through
the node's test API. The [contract] matches the trace against the harness's successful block
loads in order, excluding deferred or rejected blocks and deduplicating a repeated setup
block. It also compares both terminal identities. This check does not calculate ancestry.

[Mutations][mutations] compile a standalone copy of the Rust recorder and its test. One reports
the admitted block as best even when it lost. The other substitutes best for fin. Each must
fail the expected row comparison after the unmodified test passes. These mutations test the
instrumentation. The model faults above test the fork-choice and finality rules.

[recorder]: ../../zebra-crosslink/network-trace/src/fork.rs
[adapter]: traces/replay.py
[replay]: traces/WriterReplay.tla
[contract]: traces/contract.py
[mutations]: mutations.py
[scenes]: ../../zebra-crosslink/zebrad/tests/crosslink.rs#L4628
[zip]: https://shieldedlabs.github.io/crosslink_book/zips/draft-shieldedlabs-crosslink-finality.html#best-chain
[spec]: spec/FinalizedPrefix.tla
[model]: models/ForkChoice.tla
[runner]: check.py
[run]: ../README.md#run-locally
[order]: ../../zebra-crosslink/zebra-state/src/service/non_finalized_state/chain.rs#L3130
[best]: ../../zebra-crosslink/zebra-state/src/service/non_finalized_state.rs#L848
[candidate]: ../../zebra-crosslink/zebra-state/src/new_network/fin.rs#L140
[update]: ../../zebra-crosslink/zebra-state/src/service/write.rs#L297
[prune]: ../../zebra-crosslink/zebra-state/src/service/non_finalized_state.rs#L393
[advance]: ../../zebra-crosslink/zebra-state/src/new_network/fin.rs#L52
[publish]: ../../zebra-crosslink/zebra-state/src/service/write.rs#L490
[tie]: ../../zebra-crosslink/zebrad/tests/crosslink.rs#L3545
