# Fork choice and local finality

Use the [property browser](../README.md#browse-properties) for requirements, formal statements,
examples and correspondence claims. Capture and replay instructions follow below.

## Consensus independence

Compare two runs of the node with different local markers immediately before the same
decision or block admission. One pair changes the citation on a temporary branch. Both
nodes then select the same tip and apply the same TFC from a sibling branch. The other
pair admits the same withdrawal block on different local best chains. Replay compares
the roster, rewards, staking results and withdrawal reads. It rejects mismatched inputs
and identical markers. Matching outputs alone cannot rule out an unused read of `fin`
or an error common to both nodes, so the suite also runs the clause checks below.

To replay the four captures from a medium or full run, pass the `pairs` directory inside
the reported output directory to `python3 -B formal/fork_choice/traces/objective.py`.
Keep these local traces private.

## Roster source (S2 clause 1)

At BFT height H, [RosterSource](../consensus/spec/Roster.tla) takes positive stakes from the
exact PoW snapshot named by the TFC at H-1. If nobody has stake, carry the previous stakes
forward. Genesis can exist without a roster for height 1. Missing data cannot authorize voting.

`SlashEligible` checks the slash-fork part of VR2 before the active cap. A rule excludes its
keys from its BFT certificate height until the previous TFC's PoW snapshot reaches the rule's
activation height. All overlapping exclusions apply, including when VR1 carried stakes forward.
PoW-only rules never exclude a voter.

The draft hot-key model starts with bootstrap keys and applies a valid rotation at H+1.
The current version 2 node uses one key per identity. Replay therefore checks slash-fork
exclusions only for VR2. It does not invent a hot-key history.

`VotingRoster` checks member identity, exact power, descending stake, the larger big-endian
key first in a tie and the active cap. `FrozenRoster` compares that result with each sampled
Tenderlink engine configuration and the voters recorded for the next decision. Live samples
are matched by BFT height, including when the engine trails the host. `EmptyCertificate`
specifies the genesis exception. Its bounded check does not verify the Rust helper.

```sh
python3 -B formal/consensus/s2_roster/check.py --node
python3 -B -m unittest discover -s formal/consensus/s2_roster/traces
```

Omit `--node` for the bounded checks alone. The node scenarios vary local `fin`, introduce a
larger bond during a stall, fill two seats from a four-way tie, run a real vote and exclude the
only finalizer. The runner also checks that TLC rejects deliberate errors in the node traces.

For manual replay, set `BFT_ROSTER_TRACE` and `BFT_SNAPSHOT_TRACE` to fresh absolute paths
before processing the snapshot blocks. Keep both files across restarts of the same database.
`BftRoster 4` records block inputs, decisions and installed voters. Member IDs are digests.
The probe supplies their raw key order separately because digest order would break ties
differently. Earlier versions lack these observations and require a fresh capture.

```sh
python3 -B formal/consensus/s2_roster/traces/roster.py "$BFT_ROSTER_TRACE" "$BFT_SNAPSHOT_TRACE"
```

Replay trusts the post-block balances, raw key ordering and configured schedule. For dropped
history with unavailable balances, it checks only carry-forward. A successful manual replay
checks supplied observations. It cannot establish that a missing engine sample was unchanged.
The frozen-roster probe audit joins the cutoff to two separately sampled engine configurations,
before and after the higher stake arrives, and compares harness results across recorder modes.
The hot-key audit samples both installed rosters around the rotating finalizer's snapshot.
The roster trace supplies identities and power. The test harness separately checks the
target's installed key version and which certificates the node accepts at those heights.

## Ledger state (S2 clauses 2–4)

| Human review | What to check |
| --- | --- |
| [Rewards](../consensus/spec/Rewards.tla) | Every block pays. Check both pools and the opposite key tie rules. |
| [Staking](../consensus/spec/Staking.tla) | Use the parent chain, earlier actions and a strict WD5 comparison. |
| [Hot-key publication](../consensus/spec/HotKey.tla) | Compare the proposed version with the key in force after earlier actions, and require an active bond or a positive bank. |
| [Slashing](../consensus/spec/Slashing.tla) | Count exposure at block end and moves away inside the window. |

```sh
python3 -B formal/consensus/s2_ledger/check.py --node
python3 -B -m unittest discover -s formal/consensus/s2_ledger/traces
```

Omit `--node` for just the bounded models and arithmetic checks. For manual replay, set
`STAKING_TRACE` and `BFT_FINALITY_TRACE` to fresh paths before starting a single node from
genesis. The files include transaction IDs, balances and key digests. Keep them private.

The contextual hot-key checks in FC-S019 compare PK2 and PK4 with the test
fixtures' before and after versions and admission outcomes. The model takes
certificate validity and the effect of prior actions on stake as premises.
The Rust fixtures exercise those prior actions and confirm the exact installed
key or its preservation after refusal.

```sh
python3 -B formal/consensus/s2_ledger/hot_keys.py --model-only --node-only --controls-only
```

```sh
python3 -B formal/consensus/s2_ledger/check.py --replay "$STAKING_TRACE" "$BFT_FINALITY_TRACE"
```

Replay joins attempts to the writer's parent hashes. It checks contextual verdicts after
semantic validation, then compares transfers with post-action balances. It assumes valid
signatures, addresses and transaction balance rules. Only a first contextual rejection or a
commit is supported. The node suite also compares the post-reward balances with the snapshot
inputs in `BFT_ROSTER_TRACE` and checks the actual WD5 candidate in isolated withdrawals.
The branch-sensitive recorder audit joins contextual attempts to actual block verdicts
and checks a bank and a reverted bond against the read service. It compares enabled,
disabled and failed-open runs. Failures after opening and other scene paths need separate
evidence.
The withdrawal audit matches the same signed transaction to three parent lookups and
actual block verdicts. Under the tested rule, a missing candidate or one equal to the
unbond height causes the block containing the withdrawal to be refused. The next height
permits it.

The model uses natural numbers. [Wide](../consensus/s2_ledger/traces/Wide.tla) replaces
only arithmetic in reward replay to fit real balances and products into TLC. Python supplies
proposed quotients and residual payments. TLC verifies the division bounds, recipients,
credits and pool totals.
The harness supplies a typed slash schedule on a short calendar to exercise burns while
regtest still pays rewards. The activation block burns the prior finalizer rewards before
transactions. The same signed conversion fails in that block and succeeds in the next,
after a new bond earns commission. The replay checks both balances and the resulting bond.

## Tenderlink voting (candidates)

Review [Voting.tla](../consensus/spec/Voting.tla) for the strict thresholds, rule 11 and
equivocation. The check interprets votes held for a jump as votes admitted from a single
ordinary frame. Separate frames with insufficient weight cannot combine to move the round.

```sh
python3 -B formal/consensus/voting/check.py --node
```

`TALLY_TRACE` captures the engine's previous rows, admitted votes, jump certificate,
resulting rows and both tallies before the next drive. Use a fresh file and pass it to
`--replay`. Vote identities are local to one frame. Authentication, group admission,
roster construction, decisions and subsequent timeouts lie outside this check.
Powers share a common divisor that replay removes exactly. Replay refuses weights still
too large for TLC.

## Wallet views (WL1–WL4 candidates)

Review [Wallet.tla](../consensus/spec/Wallet.tla). `BlockStatus` and `TxStatus` use the
selected chain, `OneMoment` compares both inputs to a single view, and `MayCallFinal`
rules out promoting confirmations to finality. `ReadyToReport` treats the recency limit
as inclusive in either direction. The draft leaves the duration open.

```sh
python3 -B formal/consensus/wallet/check.py --node
python3 -B -m unittest discover -s formal/consensus/wallet/traces
```

The fixture queries the node through JSON-RPC before and after a reorg. One transaction
leaves the selected chain. Another occurs at different heights on both branches.
The replay joins the state service's answers with the actual RPC results, the writer's
block and transaction identities, and L2's durability trace. `WALLET_TRACE` contains
requested hashes. The RPC rows come from the in-process test client only. To replay a
saved run, pass `--replay` followed by the wallet, BFT finality and fin storage files.
Add `--workload HARNESS_LOG TIMING_JSONL` to match every call and actual reply.
The wallet and citation node checks both include this comparison.

`python3 -B formal/consensus/wallet/check.py --loopback /path/to/zebrad` checks
the ordinary cookie-authenticated HTTP endpoint of a disposable Regtest node. It
matches block and transaction service rows to serial replies at genesis and compares
tip, header and status replies across recorder modes.

Routine reads here are quiescent. `BeginTx` marks an additional lookup paused across
a publication for a controlled concurrency test. Reading a marker separately after
a transaction lookup can promote a discarded transaction to final. The bounded model
and regression capture this error. The normal node run does not force this schedule.

Depth and status come from separate calls. The fork fixture checks immediate replies
from the notification methods and the marker watch. A separate RPC test supplies state
answers and an ordinary Tokio watch. It requires subscription before the first query,
one new query for each watch update while waiting, and a reply only after the queried
block is reported final.

```sh
cargo test -p zebra-rpc --lib notify_block_finality_waits_and_rechecks_after_each_watch_update
```

Delivery to a remote subscriber during actual FIN publication remains open.
Wallet presentation and WL4 have model checks only.

## Block status and local finality

S1 asks whether a node reports `Finalized` precisely for `fin` and its ancestors.
A block at the same height on another branch is outside that prefix. [The test
scene](../../zebra-crosslink/zebrad/tests/crosslink.rs#L1696) queries the node's
real status service 450 times, before and after local finality appears.

The `BLOCK_STATUS_TRACE` probe records the queried hash, observed marker and actual
answer. The harness reconstructs each marker from the cited TFC's first header
and matches the exact ordered read-service responses. TLC compares the answers
with the marker's ancestry using [ReportsFinal][spec]. The same 450 responses and
writer history agree with recording enabled, disabled and failing to open.
Version 2 queues rows without waiting on the file and requires a counted `End`
footer. Older version 1 captures retain their recorded-prefix scope.

```sh
python3 -B formal/fork_choice/traces/replay.py writer.trace --rule S1 --status reads.trace
```

A controlled query paused across a reorganization found that the previous reader
could combine an old selected chain with a newer `fin` and report a sibling as final.
The reader now samples `fin` around the selected-chain snapshot and retries until
both agree. A deterministic Rust test checks the retry when the marker changes or
the chain snapshot lags. A separate local read-service test pauses its first
snapshot sample while the finality writer advances on the same committed chain.
The query resamples and returns the new classification, and the sealed status
trace agrees with the two responses. Recording enabled, disabled and failing
to open give the same service result. Concurrent branch changes and the HTTP
request boundary are outside this fixture.

## Finalized prefix

Review `FinalizedPrefix` in [Finality.tla][spec].
The [property browser](../README.md#browse-properties) contains FC-S001's explanation,
examples and limitations.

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
  for an advance. L1 replay starts with the first already-defined marker. The fork-choice
  trace assumes active BFT. The BFT history also checks the freeze when B4 applies.
  Hazard reporting, activation and persistence have separate review boundaries.

## Batched local finality

Zebra [updates fin][update] on each best-tip change. L4 permits a shortcut. For a run
of extensions A, B, C, start from the marker before A and apply L1 only at C. The result
must equal the marker Zebra recorded after C. [Replay](traces/replay.py) checks every
contiguous batch, including A–B and B–C. Single steps also have to satisfy L1.

The [bounded model](models/Batch.tla) explores up to four extensions and confirmation
depths from zero to four. Extension and Linearity matter. Suppose fin starts at G
and a citation advances it to A. If the next pointer could be null, sequential L1
would retain A, while a single update at the end would leave fin at G. The ZIP
excludes this sequence. A backward citation can cause the same discrepancy.

Capture both traces in one node run from genesis. The adapter matches admitted blocks
and checks the selected path, cited snapshot, confirmation depth and markers. It starts
after initialization, splits at losing admissions and reorganizations, and ends at the
first recorded BFT stop. At least two consecutive active extensions are required.
The three fork-choice scenarios share an initial run. The basic finality scenario
adds five consecutive advances after the first citation initializes the marker.

```sh
python3 -B formal/fork_choice/traces/replay.py "$FORK_TRACE" --rule L4 --bft "$BFT_FINALITY_TRACE"
```

The comparison covers the final hash. It does not test a batched Rust implementation,
intermediate notifications or crash recovery.

## Durable local finality

Review [the two L2 predicates][spec] against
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
Sequence gaps and partial lines are rejected. In the restart fixture, the harness also
requires the full sequence of writes and publications and reads the exact finalized height
and hash in each lifetime. Those reads and instruction outcomes must agree with tracing on,
off and after a failed open. The fixture recovers the last write; it does not cut power or
interrupt each write. Standalone replay lacks the fixture's independent tail check.

The [trace contract](traces/storage_contract.py) checks the binary scenario against the
independent harness log. Three snapshots advance fin. An abort and a normal process exit
each start a fresh process on the same database. Both must expose the last marker again.

The decided-prefix fixture opens the state-service watch while fin is unset. It
consumes both advances at settled boundaries and checks their exact heights and
hashes against the cache and the admitted snapshots. The watch stays quiet after
the off-best decision and the deferred obsolete block. All three recorder modes
agree. This exercises a subscriber that consumes each update before the next one.

A second fixture leaves the first publication unread. After the second advance,
the subscriber consumes the latest marker once and remains quiet at the next
boundary. The cache holds the two admitted markers in order. After an abort,
reopening restores the exact second marker. The trace retains both publisher
notifications, and the harness separately records what the subscriber consumed.
The delayed schedule and its recorder-mode comparison are part of FC-S004.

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
[InitialFinality][spec] compares exact block identities. The first marker
is due even when the activation block has a null fat pointer, as the ZIP requires at h2.

The [binary scenario][bootstrap-scene] named `crosslink_bft_round_decides_the_nodes_proposal`
uses a chain-derived roster at height 10 and activates at 111. The [contract][contract] reads
both heights from the harness's `SET_PARAMS` instruction and matches each admitted edge.
[Replay][adapter] follows parent links to track the h1 ancestor separately for each branch.
[TLC](traces/ActivationReplay.tla) checks the selected tip and its marker starting at genesis.
An unset marker is an observation, including at activation.

For a complete writer capture from a `FromChain` network, supply its configured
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

## Decision independence

Suppose A2 leads in work. The node learns a BFT decision whose snapshot is B1.

```text
         A1 ── A2    best
        /
       G             fin
        \
         B1 ── B2    competing branch
```

The BFT-final snapshot can move to B1 while the best tip stays A2 and local fin stays G.
Later, a PoW block B3 can make its branch win. If it cites the decision and B1 is deep
enough, fin can then advance to B1. [DecisionOnly](spec/DecisionIndependence.tla) applies
to the first step. F2 and L1 govern the subsequent block admission. A certificate that
unblocks a waiting PoW block can lead to such an admission.

The [model](models/Decisions.tla) covers decisions on either branch with fin set or unset.
The [two-branch scenario][decision-scene] has an unset marker when a decision names a block
off the best chain. The [single-chain scenario][scenes] checks later decisions with a marker
already set. Both import TFCs through [store_decision][store]. No PoW block is waiting on the
decision in either scenario. The tests assume fixed eligibility during that call.

To capture these events, set `FORK_TRACE_DECISIONS=1` alongside `FORK_TRACE` on a fresh run.
This selects version 5. The initial and commit rows keep their version 4 format. Decisions
share their sequence numbers with the other events in one ordered stream.

```text
n Decision tfcHash snapshotHash bestBefore finBefore bestAfter finAfter
```

All six values are hashes, with `-` for unset fin. The [writer][decision-state] reads its
own tip and local marker at entry and again after publishing the applied decision. Refusals,
parked attempts and restored rows emit no decision. The [contract](traces/decision_contract.py)
matches both kinds of event to the test instructions. [TLC](traces/DecisionReplay.tla) compares
the two samples. A change undone between samples would escape this check.

```sh
python3 -B formal/fork_choice/traces/replay.py "$FORK_TRACE" --rule Decision
```

A standalone replay needs at least one decision. Only the harness provides an independent
list of expected events. Use version 4 for the other fork-choice replay commands.

## BFT-final snapshot

Suppose a decided TFC carries headers for blocks 11, 12 and 13. The first header names
block 10 as its parent. Under [B1][b1] that exact parent hash is the BFT-final snapshot.
The block can lie off the best PoW chain. Local fin can be somewhere else.

The [model](models/Snapshots.tla) explores two branches and a first voted TFC that repeats
the genesis snapshot. Even in that case the published TFC must advance. During historical
replay the check counts every decided TFC reloaded into the chain as held, including when
the node permanently stopped BFT. Losing a PoW block leaves its hash in the TFC.

The [probe][snapshot-probe] reads the last held TFC's first header directly. It samples the
chain's `bft_final_snapshot()` and the current value of the decided-tip watch channel after
publication. The [contract](traces/snapshot_contract.py) matches imported TFC hashes to the
harness and resolves the first header's parent from the corresponding PoW admission. This
avoids relying on the snapshot field printed by the harness, which uses the node's accessor.
For chain-derived genesis it checks the roster block at h1. For the first voted decision,
the harness decodes the TFC from actual inline proposal bytes sent to the synthetic peer.
The contract matches that decision identity and uses earlier PoW admissions to identify
the parent of its first carried header. The competing-fork scene also compares the actual
harness outcomes with tracing on, off and unable to open its destination.

The restart scenarios exercise ordinary recovery and [historical replay][dropped-replay]
after the decided branch fell outside the reorganization limit. In both cases
[apply_decision][apply-decision] reads the hash from the TFC. Only the roster can reuse
an earlier height. The B1 invariant checks identity. The node test separately checks that
BFT stays stopped, local fin stays fixed and mining continues.

The [late replay contract](traces/snapshot_recovery.py) pairs a restart missing the newest
TFC's PoW snapshot with a restart that retains it. The missing snapshot keeps the node
at a three-TFC prefix until the exact PoW block returns. Both readers then report the
same fourth TFC as the control, with the same installed next roster. The control
publishes the fourth TFC at startup and records no later replay.

Set `BFT_SNAPSHOT_TRACE` to a fresh absolute file path and reuse it across restarts of that
database. Each startup appends a header. BFT heights start at zero in each section.

```text
BftSnapshot 1
event height tfcHash firstParent chainSnapshot publishedTFC publishedSnapshot
```

Events are `Applied`, `Restored` and `Dropped`. A dash represents a missing reader value.
Standalone replay checks the captured publications. The harness additionally checks for
missing publications and restarts.

```sh
python3 -B formal/fork_choice/traces/replay.py "$BFT_SNAPSHOT_TRACE" --rule B1
```

## Ancestry in both directions

The [model](models/Ancestry.tla) generates one source chain by validating each adjacent
pair of references. TLC checks the entire history against the path to the last target.
Neither check assumes all nodes agree on the same BFT chain.

| Source | Target | Repetition |
| --- | --- | --- |
| C1, PoW blocks | TFC hashes | A pointer can repeat. Only the initial prefix can be null. |
| C4, TFCs | PoW snapshot hashes | Only the first child can repeat the genesis snapshot. |

A higher target on a sibling branch fails both checks. C1 compares TFC identities even
when two TFCs have the same snapshot. C4 compares snapshots, excluding the confirmation
headers above them.

The [node scenario](../../zebra-crosslink/zebrad/tests/crosslink.rs#L2343) validates two
siblings, decides one and attempts to cite the other. Zebra resolves pointers against
one append-only chain. Rank orders its members, but tells us nothing about an unknown
sibling. The commitment check refuses that citation before the gate: the sibling has the
cited height of the parent's TFC, so the leaf its pointer makes cannot extend the parent's
history whichever TFC arrives. A citation of the next, undecided TFC is held pending there.
[Synthetic histories](traces/test_ancestry.py) exercise both branches as known targets
and reject a switch between them.

Set `ANCESTRY_TRACE` to a nonexistent file in a writable directory. Capture one fresh
node lifetime from genesis with all validations and publications, without a restart.
The [adapter](traces/ancestry.py) rebuilds the two trees from parent hashes. A positive
verdict alone never inserts a block. Only a matching publication does so.

```text
Ancestry 1
Gate   block parent parentCitation citation verdict
Commit block parent citation
Check  tfc parentTFC snapshot verdict
Decide tfc parentTFC snapshot
```

A dash denotes absence. A question mark denotes an unavailable parent header at a deferred
gate. The harness checks `Accept`, `Reject` and `Defer` against the submitted instructions.
The commitment check precedes the ancestry gate: in this scenario the three invalid
pointer histories, a regressed citation, a cleared one and the sibling's, are rejected
there, and the citation of the undecided TFC is held pending there, so none produces a
`Gate` row. The contract requires ordered, hash-matched commitment rejection messages
for the three invalid blocks and a passing, completed harness instruction for the
pending block; it still matches every positive gate, TFC check and publication. The
pending outcome is **not** a gate observation, and this capture cannot show how the
pending block would be judged at the later gate.
The audit matches each publication's parent and reference to the preceding accepted
verdict. It checks the completed harness outcomes and retained certificate count with
recording enabled, disabled and after a failed open.
TLC checks successful validations and publications. An absent rejection without
independent pre-gate evidence cannot establish that the node saw an invalid candidate.

```sh
python3 -B formal/fork_choice/traces/replay.py "$ANCESTRY_TRACE" --rule C1
python3 -B formal/fork_choice/traces/replay.py "$ANCESTRY_TRACE" --rule C4
```

## Local finality with different TFC holdings

C2 compares two completed L1 updates. In the [paired test][holdings], each node holds
a different child of the same TFC. The PoW tip at height 20 cites their parent.

```text
                         TFC A (snapshot 13)    left node
                        /
genesis -- parent (10)                         cited by both
                        \
                         TFC B (snapshot 14)    right node
```

Both nodes advance `fin` from block 4 to block 10. Using the latest held snapshot instead
would give 13 on the left and 14 on the right. [The model](models/Holdings.tla) varies
the starting marker, citation, confirmation depth and B4 status and checks this faulty policy.

To compare two `BFT_FINALITY_TRACE` captures, end each at the tip change under review.

```sh
python3 -B formal/fork_choice/traces/replay.py left.trace --rule C2 --peer right.trace
```

[Replay](traces/HoldingsReplay.tla) requires the same previous `fin`, old tip, selected
chain, resolved citation, confirmation depth and stop status, with different latest
snapshots. The suite also uses `ANCESTRY_TRACE` and the harness logs to check the TFC
identities and parent links. A deferred block supplies no completed update to compare.

## Local finality under conflicting TFCs

C3 asks whether honest nodes can finalize incompatible PoW blocks while their confirmed
prefixes agree. In the [paired test](../../zebra-crosslink/zebrad/tests/crosslink.rs#L2265),
each isolated node receives a different child of the genesis TFC. The confirmation headers
in those TFCs do not enter either node's best chain.

```text
              A -- X        X cites the TFC for A
             /
... -- P -- F
             \
              B -- C -- Y   Y cites the TFC for C
```

At depth three, removing the last three blocks leaves the left chain ending at `P` and
the right chain ending at `F`. Those are also the observed values of `fin`. They differ
by one block, but `P` is the parent of `F`, so the nodes agree on everything both finalized.

Capture `BFT_FINALITY_TRACE` separately for each node from the same genesis with the same
confirmation depth. The suite also checks `ANCESTRY_TRACE` and the harness log to confirm
the two decisions are siblings. To replay the finality traces alone, run

```sh
python3 -B formal/fork_choice/traces/replay.py left.trace --rule C3 --peer right.trace
```

[Replay](traces/AgreementReplay.tla) compares every pair of observations, even at different
times on the same node. If the confirmed prefixes conflict, replay rejects the input because
C3's premise failed. Otherwise it checks that one finalized path is a prefix of the other.
This checks the safety implication only. Whether different TFC holdings change which blocks
a node accepts or defers is a separate question.

## Live branch feedback

Build the crosslink test binary with `cargo test --locked -p zebrad --test crosslink --no-run`
in `zebra-crosslink`. From the repository root, set `binary` to its absolute path and
`capture` to a new private directory. The driver runs three isolated regtest processes
and checks the resulting directory with `replay.py --rule Feedback`. Keep the exported
certificates, serialized block, local paths and logs private.

```sh
python3 -B formal/fork_choice/traces/capture_feedback.py --binary "$binary" --out "$capture"
BRANCH_FEEDBACK_CAPTURE="$capture" python3 -B -m unittest discover -s formal/fork_choice/traces -p test_feedback.py
```

`formal/tools/verify.py --property FC-S006 --tier all --strict` builds the harness,
runs the capture with `--audit`, and checks the parser and TLC controls. The capture
manifest records source, binary and checker fingerprints. Each process runs from the
same temporary executable path, which survives a concurrent Cargo rebuild. The audit
runs each scene with tracing enabled, disabled and with unopenable recorder targets. The validator
decision packets and mined block are compared across runs. All three roles also check
their final PoW tip, local fin and decision count through the node harness. The failed-open
case covers recorder initialization. A left-validator run with only the feedback
recorder enabled must emit the same ordered `Begin`, `Accepted` and `Writer` rows,
decision packets and mined block as its complete capture. The comparison collapses
consecutive identical empty proposal polls. The bounded scenes contain no live peer delivery,
midstream write failure, or restart.

Branch feedback queues rows without waiting for its file. An explicit cutoff closes the
queue. The writer appends the ordinal `End` only after draining it. A full queue or file
error leaves an incomplete capture. The separate BFT finality file still records its
observations synchronously.

Repeated captures can differ in diagnostic rows such as template polling IDs and nil
votes. The audit compares exported bytes across modes. Separate TLC replays validate
the observations that each enabled capture produced.

The fork recorder samples the sync writer before decision admission and after the
decision row is written, applied and published. A refused, deferred or failed write
returns before the successful decision sample. Stored replay uses a distinct finality
event. The PoW admission sample follows the writer's fork and fin update and precedes
notification of readers. Tenderlink's signing rows follow successful signer calls
after the intent checkpoint. They establish completed signatures for the replay,
with transport handoff outside this slice. The branch scenes assert that the initial
25 post-genesis decisions are complete before introducing the competitors so an
in-flight proposal cannot change which history the comparison exercises.

Both validator runs use the same sole bonded key in alternate histories. They accept
opposite siblings first, keep the incumbent at equal work and extend it. A distinct
observer sees right first, switches to the longer left fork and imports the left
run's 26 signed decisions and block through the harness. The observer uses `Import`.
Its signatures are never assumed. No live peer delivery or independent quorum is tested.

The [join](traces/feedback.py) checks local ordinals, writer and signer order, exact
branches, config, TFC parents, certificate identities and the template, built block,
header commitments, admission and verdict. The test disables PoW solving. Matching
decision and block identities connect processes. Ordinals only order local observations.
The [replay](traces/FeedbackReplay.tla) checks 21 competing or citing admissions,
52 fresh constructions, 104 separate value vote checks and 81 decisions including
genesis. Decision 26 names the branch block at 1012. Only the citing extension at
1016 moves fin there. The fixture has no waiting block that the decision could unlock.

Signing is paired with the latest writer observation. This supplies no atomic read
of best at signing. A [separate simulated host](../../tenderlink/src/engine/tests/proposal_view.rs)
changes best before the real Tenderlink signer. It signs the original proposal,
withholds the value prevote and votes nil on timeout. A frozen view permits the
stale value vote. The [construction cap](spec/DecisionIndependence.tla) describes
the fixture. Neither template refresh on tip change nor the treatment of completed
old work is settled by these traces. A stale parent and an older compatible
citation are separate questions.

## When the decided branch loses

Suppose the reorganization limit is two blocks and the newest held TFC names B.

```text
             A ── A2 ── A3    best
            /
    G ── H
            \
             B ── C           decided branch
```

- **B2** alone permits fin at G, H or B. A is a sibling of B and C is too new.
  While A3 is best, F1 further restricts fin to G or H.
  [PrefixStep](models/PrefixStep.tla) checks why the bound survives one update.
  An earlier snapshot is on the same path by agreement and Linearity. L1
  can advance only to an ancestor of a cited snapshot or to that snapshot itself. B4
  preserves the old marker. The induction step is bounded to the two modeled branches.
- **B3** still applies at A2. A switch would replace exactly two blocks. The node must
  retain B and its bonds even while A2 wins. For a pending decision, the check observes
  whether the node queues a missing block. Eventual delivery depends on peers.
- **B4** applies at A3. The node can keep mining, but its local marker must stay fixed,
  including across restart. The [model](models/Participation.tla) also covers discovering
  the conflict when a peer supplies a missing block for a pending decision.

### When can the node follow BFT?

[CanFollowBFT][spec] decides whether B3 and L1 apply. B4 checks the node's response
against the same result. The current stop flag is an output to check.

| Evidence | B3 and L1 | B4 |
| --- | --- | --- |
| A block is missing and no conflict is established | Fetch it. Apply L1 normally. | Stay active. |
| Switching would replace exactly the allowed number of blocks | Retain the branch and apply L1. | Stay active. |
| A known required block is past the limit | Freeze fin on this step. | Stop BFT. |
| A previous stop is recorded | Keep fin frozen. | Remain stopped across restart. |

The applied snapshot and a block fetched for a pending decision can differ. The latter can
establish a conflict without replacing the B1 snapshot. A node waiting for data still has
to validate a proposal before voting.

### Reorganization below the decided snapshot

[R1](models/Reorg.tla) keeps the decision fixed while best switches away and back.
A higher PoW block on the other branch cannot extend the decided snapshot. The host
must refuse to propose from it. F1 and B2 bound fin to the common prefix. An absent
citation gives no L1 candidate. An earlier citation caps the candidate at that snapshot.

The fixture switches away with no citation, cites an earlier decision, then switches
back before citing the newest decision. The host can propose again on return. The
fixture demonstrates progress in one history with BFT active. B4 stops are permanent.

`Proposal <considered> <offered>` records the host's candidate hash before the ancestry
check and the snapshot in its reply. A dash means absent. This differs from
`Output Proposal`, which records signing. R1 replay requires a proposal attempt with
a candidate on the divergent branch. The audit brackets each actual host reply with
independent best-tip and fin reads. It derives candidates from those tips and the
harness's PoW admissions. All three recorder modes agree on the observed outcomes.
The fixture stops at the host reply.

### Replay B2–B4, L1 and R1

Use a fresh absolute `BFT_FINALITY_TRACE` path from genesis through all restarts of one
database. B4 needs version 2 or later, and interrupted recovery needs version 3.
R1 needs proposal rows.
The [writer][participation-probe] records startup, admissions, decisions, missing
blocks, confirmed conflicts and proposal responses. Capture small test histories. Each observation can enumerate
the branch's bonds. The [adapter](traces/participation.py) rebuilds paths from admissions
and compares them with the harness log. It retains discarded branches across restarts.
Use L1 on a history containing an admission with a previously defined marker.

```sh
python3 -B formal/fork_choice/traces/replay.py "$BFT_FINALITY_TRACE" --rule B4
python3 -B formal/fork_choice/traces/replay.py "$BFT_FINALITY_TRACE" --rule L1
python3 -B formal/fork_choice/traces/replay.py "$BFT_FINALITY_TRACE" --rule R1
```

The fixtures create bonds without withdrawals or redelegating. B3 checks creation locations
on the snapshot path and aggregate availability. B4 checks the task handle, stop record,
decisions and marker at writer boundaries. Neither check establishes network liveness.

The B2 audit checks an earlier cited marker on the common prefix while the latest
snapshot still lies off the best chain. It reconstructs both ancestry paths from
admissions and reads fin and snapshot eligibility independently. All three recorder
modes agree when the decided branch wins and the obsolete branch is deferred.
At that finalization boundary, the harness reads all bond rows at the exact database
tip and the stake aggregate keyed by that hash. It compares both with staking replay
of the admitted prefix and rejects a query for the earlier finalized snapshot.

The B3 restart audit reads the exact applied TFC before the crash, while its
snapshot is missing, and after recovery. It matches the queued PoW hash to a
synthetic peer's by-hash reply and the recovered TFC to the stored decision.
The harness checks the hold, its release, and that restore ran once. At both best
tips above the finalized database, it compares known active bonds and all positive
voting powers with replay of the admitted prefixes. Extra nonfinalized bonds and
historical hash lookups remain open. All three recorder modes agree in this crash
schedule with synthetic peer delivery.

### B4 signing and transport

Aborting an async task can leave a synchronous operation in progress. Tenderlink shares a
lock with the node's stop path. It holds the lock while signing a vote or proposal header
and again when offering a batch to synthetic peers or STP. B4 closes both paths before
the stop record is written. A signed vote waiting in the runtime cannot leave after that.
STP can still deliver packets handed off earlier.

[NoOutputAfterStop][spec] checks `Output` rows between successive writer observations.
An active interval can contain signatures and handoffs. The first conflict must end in
`Output Stop`. A restart from a stopped database emits only that stop, which can precede
the writer's header. Replay includes trailing events after the last writer observation.
The signing scenario checks that both vote phases actually produce observations.
`Handoff` covers any nonempty BFT batch, including status and evidence. It records the
offer, without claiming acceptance or delivery.

The depth-stop audit matches the ordered admissions, decisions and restarts to actual
harness observations. It checks the finalized marker, PoW tip, durable stop reason and
the mined block's parent in all three recorder modes. The parked-decision audit joins
the observed prevote and the by-hash request answered by a synthetic peer to the parked
TFC and confirmed conflict. It compares the stop record, applied BFT chain, fin and continued
PoW across the same recorder modes. The live signing audit checks that synthetic peers
receive the inline proposal and both votes for its exact TFC. It checks signature order
and handoff intervals up to the applied decision in all three modes. Enter is observed
only at the signer probe in this scene. Packet-by-packet attribution remains open.

On a database error, `StopWriteFailed <hash>` follows the stop. A visible write can still
be absent after a crash. Replay remembers the conflict across restarts in either case and
checks that participation stays closed and `fin` stays fixed. A complete capture starting
before the first decision is required. Previously successful writes must survive.
An unconfirmed stop write terminates the process before the irreversible PoW commit.
On reopening, a durable record keeps the node stopped permanently. A parked certificate,
an unreplayed decision or a conflict at the last reversible depth holds participation and
`fin` during recovery. A temporary hold still permits fetching missing data. It is distinct
from an established conflict. Version 3 reports the hold and the unresolved decision.
The usual node scenarios exercise successful writes. Separate crash tests inject failures
before and after writing the marker, preserving all earlier durable decisions.

## Scope of the fork choice model

[The model][model] starts after activation, with fin defined. G stands for the shared prefix up
to that point. Each step receives one eligible block whose parent is already known. The tree
fixes the work added by each block and the snapshot its certificate names. A dash means no
pointer. The model treats the certificates and their ancestry as valid inputs. It omits block
validation, voting, miners, missing data, pruning, persistence and restarts.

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
The state writer formats each row and submits it to a bounded queue. A separate thread
writes rows in order. Opening the file and writing its header happen at startup. Row
construction still reads ancestry on the state writer.

Each row begins with a consecutive sequence number. Hashes are 64 lowercase hex digits.
A field ending in H gives the height of the following block.

```text
ForkChoice 4
1 Initial bestH best finH fin [ancestors...]
2 Commit childH child parent bestH best finH fin [ancestors...] | work limit sigma snapshot
End 2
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
  admission inputs and a trace starting at genesis. [Transition replay](traces/TransitionReplay.tla)
  rebuilds paths from raw parent edges. Python sums integer work exactly and maps each pair
  of totals to ordered ranks for TLC, preserving ties even beyond TLC's integer range.
  The checks assume successful admission implies eligibility. They cannot catch a valid
  chain wrongly rejected before the probe.
- Versions 4 and 5 require `End n`, where `n` counts the rows preceding it.
  The recorder writes it after sealing and successfully writing every queued row.
  Queue overflow, oversized rows and write errors leave the capture incomplete.
  The seal marks the writer cutoff and does not attest filesystem durability.
  Version 2 and 3 captures remain replayable with their original prefix scope.

### Capture and replay

The node includes the recorder in every build. To enable recording, set `FORK_TRACE` to a fresh
absolute file path for each run. Run these commands from the repository root.

```sh
cargo build --locked --manifest-path zebra-crosslink/Cargo.toml -p zebrad
capture=$(mktemp -d)
FORK_TRACE="$capture/writer.trace" zebra-crosslink/target/debug/zebrad start
# Shut the node down gracefully before replay. Select F1, F2 or L1.
python3 -B formal/fork_choice/traces/replay.py "$capture/writer.trace" --rule F2
```

[ForkRecorder](../../zebra-crosslink/network-trace/formal/ForkRecorder.tla) models the bounded queue, one in-flight row,
failures and the explicit seal. The [configuration](../../zebra-crosslink/network-trace/formal/ForkRecorder.cfg) checks
five offers and queue capacity two. Its completion invariant requires an explicit seal
and a fully written prefix. Disabling either condition produces a counterexample.
The model does not assume a blocked file will become writable.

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
[holdings]: ../../zebra-crosslink/zebrad/tests/crosslink.rs#L2228
[scenes]: ../../zebra-crosslink/zebrad/tests/crosslink.rs#L4849
[decision-scene]: ../../zebra-crosslink/zebrad/tests/crosslink.rs#L2445
[store]: ../../zebra-crosslink/zebra-state/src/new_network/bft.rs#L2841
[snapshot-probe]: ../../zebra-crosslink/zebra-state/src/new_network/bft.rs#L2029
[apply-decision]: ../../zebra-crosslink/zebra-state/src/new_network/bft.rs#L2103
[dropped-replay]: ../../zebra-crosslink/zebra-state/src/new_network/bft.rs#L3209
[b1]: ../../crosslink_book/src/zips/draft-shieldedlabs-crosslink-finality.md#bft-finality
[participation-probe]: ../../zebra-crosslink/zebra-state/src/service/write.rs#L193
[decision-state]: ../../zebra-crosslink/zebra-state/src/service/write.rs#L232
[bootstrap-scene]: ../../zebra-crosslink/zebrad/tests/crosslink.rs#L5899
[zip]: https://shieldedlabs.github.io/crosslink_book/zips/draft-shieldedlabs-crosslink-finality.html#best-chain
[local-finality]: https://shieldedlabs.github.io/crosslink_book/zips/draft-shieldedlabs-crosslink-finality.html#local-finality
[activation]: https://shieldedlabs.github.io/crosslink_book/zips/draft-shieldedlabs-crosslink-finality.html#activation-stages
[spec]: ../consensus/spec/Finality.tla
[model]: models/ForkChoice.tla
[runner]: check.py
[run]: ../README.md#run-locally
[order]: ../../zebra-crosslink/zebra-state/src/service/non_finalized_state.rs#L285
[best]: ../../zebra-crosslink/zebra-state/src/service/non_finalized_state.rs#L859
[candidate]: ../../zebra-crosslink/zebra-state/src/new_network/fin.rs#L147
[restore]: ../../zebra-crosslink/zebra-state/src/service/write.rs#L368
[initial]: ../../zebra-crosslink/zebra-state/src/service/write.rs#L380
[update]: ../../zebra-crosslink/zebra-state/src/service/write.rs#L407
[prune]: ../../zebra-crosslink/zebra-state/src/service/non_finalized_state.rs#L395
[advance]: ../../zebra-crosslink/zebra-state/src/new_network/fin.rs#L54
[publish]: ../../zebra-crosslink/zebra-state/src/service/write.rs#L643
[tie]: ../../zebra-crosslink/zebrad/tests/crosslink.rs#L3776
