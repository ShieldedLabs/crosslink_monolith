# Reconnecting to one configured seed

NET-S001's requirement, assumptions and examples are in the
[property browser](../../../../formal/README.md#browse-properties).

## Review the pass condition

Read **`MeetsSeedDeadline(rows)` in [SeedDeadline.tla](spec/SeedDeadline.tla)**. The whole specification
fits in one file. The [registry](../../../../formal/properties.toml) names this statement and
its four definitions under `[property.human_review]`.

A row records an event and its time for one seed. Times are ordered pairs of seconds and
nanoseconds. The trace begins at observed loss and includes an explicit final `End` row.

1. `Starts` lists the events that open a new 90 s budget. `Stops` lists the two ways to
   authenticate. `MaxGap` gives the limit in seconds.
2. `NET-S001` keeps those events and `End`. Look at each consecutive pair. After loss or
   a fresh send, the next mark must arrive on time. A duplicate loss cannot reset the clock.
   After authentication, any amount of time may pass before the next loss or `End`.
3. `OnTime` compares the timestamps. When their whole seconds differ by 90, the later
   nanosecond field must be no greater than the earlier one.

The property browser includes examples for fresh sends, retransmissions and the exact deadline.

## Review the correspondence

Choose a group under `property.correspondence` in the registry. See the
[verification guide](../../../../formal/README.md#run-locally) to run the suite.

- [Packet replay](traces/TraceValidation.tla) compares the reviewed `NET-S001` statement
  with a [running clock](models/DeadlineClock.tla). TLC checks `SpecAgreement` at the end of
  the trace or at the first missed deadline. An early failure is compared against the prefix
  ending at the offending timestamp. `ValidEpisode` checks session order and `RetryDeadline`
  reports the first late row. A regression test deliberately resets the running clock on
  a dial request and checks that the formal statement catches the mistake.
- [The reference model](models/SeedReconnect.tla) explores a finite retry policy. It checks
  the running clock against `OnTime` in each reachable state. Matching a finite set of traces
  leaves equivalence between the clock and `NET-S001` on arbitrary runs unproved.
- [Node replay](#review-node-replay) checks decisions and command handoffs. Only the
  [loopback test][wire] observes packets. Its receive times approximate send times.

## Review node replay

Start with `[property.correspondence.node]` in the [registry](../../../../formal/properties.toml).
The six claims appear in the same order in [NodeObservations.tla](spec/NodeObservations.tla).
Each predicate sees the current row as `now`. The helper `Prior` returns the most recent
earlier row matching any of the requested events, or `Start` if there is none.

| ID | Predicate | What to examine |
| --- | --- | --- |
| C01 | `HandoffDeadline` | When does the 90 s budget start, renew and stop? |
| C02 | `SelectionMatchesSnapshot` | Does the decision match the snapshot passed to the call? |
| C03 | `BaseSubmission` | Does the base consumer follow through on its own selection? |
| C04 | `QueueBeforeHandoff` | Was the queue entry still outstanding? |
| C05 | `SessionTransitions` | Does each loss follow an authenticated session? |
| C06 | `SelectionCoverage` | Did the selection hook run at least once? |

### Walk through NET-S001-C01

1. Read `HandoffDeadline` in [the shared spec](spec/NodeObservations.tla). The last session
   event must be a loss for the clock to be active. Time runs from that loss or the last
   `HandedOff`, whichever is later. The predicate uses the same inclusive `OnTime` comparison
   as [the packet spec](spec/SeedDeadline.tla).
2. Imagine a loss at 1 s, a queue entry at 2 s and handoff at 91 s. The gap is exactly
   90 s. Moving handoff one nanosecond later fails because `Prior` excludes the current row.
   With no handoff, `End` at that same late time also fails.
3. Open [NodeTrace.tla](traces/NodeTrace.tla) and [NodeTrace.cfg](traces/NodeTrace.cfg).
   The model visits every row, including `End`. The config asks TLC to check all six predicates.
4. In [Hub::flush_controls][transport], follow `try_connect` through the early return when the
   ring is full. Only acceptance reaches [SeedTrace::handed_off][recorder]. Compare this with
   [the blocked and accepted cases][contracts] and `test_queued_is_not_handed_off` in the
   [replay tests](traces/test_trace.py).

Even if all six checks pass, STP might have accepted the command without sending a new
handshake packet. The [loopback test][wire] provides separate evidence for NET-S001.

## What the model checks

| Question | Check in the model |
| --- | --- |
| B stays offline | `RetryDeadline` checks the 90-second limit even when B never answers. |
| B stays reachable | `Recovery` checks eventual connection given `TransportProgress`. |

Recovery assumes the transport eventually completes one of the repeatedly available outbound
handshakes. B may also connect to A first.

Each tick represents one second. The example policy queues the first dial when A observes the
disconnect. For later attempts it queues a fresh dial 89 seconds after the preceding start, even if
that handshake is still outstanding. A queued dial may wait up to one second for local service. That
time counts toward the deadline. The Rust implementation has its own timers. The tests below check
specific executions against the deadline.

A fresh send replaces A’s previous outbound attempt. Its first packet can be lost, delayed in
flight, or delivered to B. Only a delivered packet lets B finish that outbound handshake. If B
initiates a connection, the model assumes A accepts the authenticated session.

## A failure you can reproduce

Run these commands from this directory with TLC on your path. A temporary directory lets
TLC resolve the shared specification without writing into the source directories.

```sh
work=$(mktemp -d)
cp spec/*.tla models/* "$work"
cd "$work"
tlc -config SeedReconnect.cfg SeedReconnect.tla
tlc -config HungDial.cfg SeedReconnect.tla
tlc -config SlowQueue.cfg SeedReconnect.tla
```

The default configuration should pass. With `HungDial.cfg`, TLC should report a violation
of `RetryDeadline`. Here is the counterexample with repeated ticks condensed.

| Time since disconnect | What happens |
| --- | --- |
| 0 s | A observes the disconnect and queues a dial. B is offline. |
| 0 s | A sends the first handshake packet immediately. B gives no answer. |
| 89 s | The faulty rule sees the handshake still outstanding and skips queueing a fresh dial. |
| 90 s | This is the last instant a fresh start could meet the deadline. |
| 91 s | A has missed the deadline. |

The third run allows two seconds for local service. A queues a fresh dial at 89 seconds as intended,
but TLC finds that it can still be queued at 91 seconds. Counting a queued request as a send would
hide this failure.

## From TLA+ to Rust scenarios

[The generator](scenarios/generate.py) stages the specification and models in a temporary
directory. It runs TLC with one worker, fingerprint index 0 and seed 1. The checked export
format is TLC 2.19 DOT with action labels. The model and two faulty policies produce inputs
for the same [Rust test](../../tests/seed_scenarios.rs).

1. For every labeled edge, find a shortest path from either initial state to its source,
   then append the edge. Ignore TLC's synthetic stutter edges. Save the original graph and
   the mapping from each generated case to its source edges in `origins.json`.
2. Map ticks to whole seconds and queued ticks to temporary control-ring pressure. A modeled
   fresh send gives Rust an opportunity to run. Rust chooses whether to request a dial.
   Packet loss, delivery and reachability remain internal to STP until an outcome is observed.
   Failure and authentication are injected at the public transport boundary.
3. Collapse identical input schedules. Run each with the base consumer alone and with the
   shared Tenderlink seed scheduler. The order of service alternates by second. Each unpaused
   second has a regular service pass, plus any explicitly scheduled service opportunities.
4. Also project the two TLC counterexamples and add [hand-written schedules](scenarios/Directed.tla)
   for exact deadlines, pauses, blocked dispatch, two losses and a callback while queued.

The [simulation](../../../../tenderlink/src/transport/simulation.rs) runs the real selection,
admission, coalescing, timeout and session code. It binds an ephemeral loopback endpoint and
leaves the pump stopped. The simulated control ring can accept or refuse a command. It keeps
an independent record of accepted addresses. No actual packet is sent. The scheduler uses
virtual seconds and the test labels trace rows with the step time. This covers serialized
service orderings, without running the entire concurrent Tenderlink runtime.

The Rust test checks selection, session state, acceptance and the time between accepted
commands. The ten named traces also go through [TLC replay](scenarios/replay.py). Two negative
controls deliberately prevent service for longer than the budget. Only a violation of
`HandoffDeadline` counts as the expected result. These are diagnostic failures under
injected conditions. Neither establishes a packet deadline violation in a live node.

The model and Rust policies can diverge. In the slow-queue example, the model schedules its
retry at 89 seconds. In the simulated silent case, the Rust reservation expires at 60 seconds
and the next command can be accepted before that pressure begins. Inspect `SlowQueue.trace`
and `RetryBoundary.trace` together. A real STP attempt can finish earlier still.

### Replaying and changing a case

From the repository root, with TLC available, use a fresh directory for the corpus.

```sh
seed=zebra-crosslink/peer-networking/formal/seed_networking
out=$(mktemp -d)
python3 -B "$seed/scenarios/generate.py" "$out"
export SEED_CASES="$out/cases.json"
cargo test --manifest-path zebra-crosslink/Cargo.toml --locked -p peer-networking \
  --features seed-simulation --test seed_scenarios -- --ignored
python3 -B "$seed/scenarios/replay.py" "$out"
python3 -B "$seed/mutations/run.py" "$SEED_CASES" "$out/mutations"
```

Set `SEED_CASE=CallbackTwice` on the Cargo command to inspect one case. The full replay
requires the complete corpus. Captures for the named cases and failing schedules live in
`simulation/` next to `cases.json`. Simulation requires the `seed-simulation` feature.

The [mutation list](mutations/cases.toml) names the edit, witness case and expected failure
for each deliberate bug. The [runner](mutations/run.py) first runs an unchanged baseline.
It applies each edit separately to a private copy and restores that copy between runs.
Ambiguous edits, build failures and unrelated panics are errors. A successful mutant test
means the bug survived. The isolated Cargo cache is under `zebra-crosslink/target/formal-mutations`.

## NET-S001 in Rust

[Zebra's sync loop][sync] calls [`PeerManager::reconnect_seeds`][manager] on each pass.
When active, [Tenderlink][runtime] also requests missing seeds once per second. Each caller uses its
last view of live STP sessions. Both consumers share one [transport hub][transport].

### From disconnect to the next handshake

1. A normal disconnect removes the session. An explicit drop by either consumer closes
   the shared session and backs off outbound requests for that key for one second, doubling
   up to 64 seconds after repeated drops. The peer can still call back during backoff.
2. After backoff and allow-list checks, the transport admits a dial if there is capacity
   and no session or attempt already holds the key. It queues a connect command. A full
   control ring delays handoff. The default 60-second local expiry starts at admission.
   Joint accounting and seed recovery hold the place for at least 45 seconds from handoff.
3. STP 7.0.0 consumes commands independently. Duplicate commands for an active attempt can
   have no effect. For a silent seed, STP repeats the saved Noise client hello during a
   roughly 30-second attempt. A failed attempt releases the local reservation when the
   transport processes `ConnectFailed`. Another request can then start a new attempt.
4. An admitted `Connected` event restores the live session. A pending local dial for that
   key is cleared, including when the peer connects first.

On a network change, STP owns the automatic restart and its 30-second deadline. During
that time the transport hides the session and suppresses duplicate dials. A restarted
peer can also replace an existing session, yielding `Replaced` followed by `Connected`.
The local 60-second expiry applies to ordinary pending dials, not these retained sessions.

### Mapping the model to observations

| Model event | Observation or test input |
|---|---|
| `Init` | A observes the disconnect. Earlier outage detection time is outside NET-S001. |
| `Tick` | Advance the hub clock in a test. STP itself runs on monotonic wall time. |
| `SendFresh` | First packet of a distinct encrypted handshake. Queueing a dial leaves age alone. |
| `DialFailed` | STP reports failure of an active handshake. |
| Authentication | An admitted live session appears in the transport snapshot. |

The example model allows one second of queue delay. Rust's 60-second local expiry and
STP's 30-second attempt lifetime cover different intervals. Neither provides a bound on
queue service or a guarantee that a packet was sent.

### Running the checks

From the repository root, run the peer tests and the two Tenderlink seed tests.

```sh
cargo test --locked --manifest-path zebra-crosslink/Cargo.toml -p peer-networking
cargo test --locked --manifest-path tenderlink/Cargo.toml --lib seed
```

The hub test supplies a clock at the backoff and local timeout boundaries while the STP
pump is paused. The Tenderlink test observes requests through the transport's allow-list counter.
The discovery test checks suppression for a live session and resumption on disconnect.

## Does each Rust function emit the intended rows?

Run these tests from the repository root. The transport tests need IPv6 loopback.
They run during normal library tests. The filter selects just these seven.

```sh
cargo test --locked --manifest-path zebra-crosslink/Cargo.toml -p peer-networking \
  --lib trace_contract
cargo test --locked --manifest-path tenderlink/Cargo.toml --lib trace_contract
```

The test-only [TraceProbe][probe] gives a function the same observer as a running node.
For each call the test supplies an independent list of expected payloads. The probe reads
the recorder's queue directly and uses the production row formatter. It compares the exact
order, count and contents, and checks that timestamps fall within the call. An empty list
requires silence. Keep other producers idle during the call so attribution is unambiguous.

For example, the [transport tests][contracts] fill STP's control ring before calling
`flush_controls`. That call must produce no row. After the pump drains the ring, one call
must emit exactly one `HandedOff`. A further call must be silent.

| Rust function | What the tests check |
| --- | --- |
| [PeerManager::reconnect_seeds][manager] | Snapshot and newly appended seed, excluding old dials. |
| [Tenderlink Network::exchange][runtime] | One BFT request when due and none between deadlines. |
| [Hub::service][contracts] | Caller, request order, filtering and coalescing. |
| `initiate`, `flush_controls` | Local queue insertion, duplicate suppression and acceptance. |
| `handle_event` | Visible session changes, failures, unrelated peers and refused sessions. |
| `close_now`, `close_unwanted` | One loss at the first close, including grace period expiry. |

One test deliberately watches a seed absent from the manager's configuration. The correct
observation is `Selection 0 0`. A recorder that inferred the desired answer from the snapshot
would emit `Selection 0 1` and hide the problem. TLC would reject the accurate row under the
configured-seed assumption. These checks test different claims.

The [integration test][wire] separately exercises the writer thread and file format. The
per-call tests cover the inputs listed above. They cannot guarantee coverage of every future
branch or establish which private helper in a call emitted a row.

## Trace a running node

The node includes the [recorder][recorder] in every build. To enable recording, set `SEED_TRACE`
to a fresh file path for each run.
Run from `zebra-crosslink/` with Python 3 and `tlc` on your path.

```sh
cargo build --locked -p zebrad
capture=$(mktemp -d)
SEED_TRACE="$capture/node.trace" SEED_TRACE_INDEX=0 target/debug/zebrad start
# Stop normally with Ctrl-C, then replay the closed file.
python3 peer-networking/formal/seed_networking/traces/check_trace.py "$capture/node.trace"
```

Use a new absolute file path for each run. `SEED_TRACE_INDEX` defaults to 0 and selects one
entry from the parsed initial seeds, skipping invalid entries. A bad index or file creation
error logs an error and leaves the node running without capture. The trace contains elapsed
monotonic time and observations. Addresses, keys, session hashes and packet contents stay local.

A bounded channel feeds one writer thread. If the writer falls behind and fills the channel,
capture stops. A normal shutdown writes `End` after the final observation. The checker rejects
files missing that marker. Use short captures since the file grows with every sync pass and
TLC loads the entire run into memory.

### Reproduce a real disconnect

After the build above, run the [two-node regtest](traces/run_regtest.py) with Python 3.11+ and
TLC. On Linux it also needs user and network namespaces, `unshare` and `ip`, and uses only
isolated loopback. On Windows the two nodes run on the host network: pass the node with
`--binary`. It starts from fresh state, and preserves the trace and logs under
`target/seed-node-*/`. The directories also contain local test identities.

```sh
python3 -B peer-networking/formal/seed_networking/traces/run_regtest.py
```

A starts before seed B. After authentication the test stops B. It waits for A to observe
the loss and hand another command to STP before restarting B. It then waits for the new
session, stops both nodes cleanly and runs TLC. STP's time to detect the outage is separate
from the retry budget.

### How production code corresponds to trace rows

| Event | What the observer reads |
|---|---|
| `Start` | The recorder opens before the sync loop starts dialing. |
| `Selection live requested` | [PeerManager][manager] input snapshot and newly appended dials. |
| `BaseRequested`, `BftRequested` | [Hub][transport] inputs before backoff and allow-list filters. |
| `Queued` | A slot was reserved and the address entered the pending queue. |
| `HandedOff` | STP's public `try_connect` returned true. |
| `DialFailed` | STP reported a failed attempt. |
| `Authenticated`, `Disconnected` | The seed became visible or ceased to be live in the hub. |
| `End` | The sync loop closed its capture. |

The two bits on each `Selection` row are independent observations. The first reports whether
the seed was in the snapshot. The second reports whether that call appended it to the output.
The recorder checks the full configured address. Peer selection uses the shorter STP
connection key. A collision could therefore surface as a mismatch.

`traced_seed_matches_its_own_first_wire_hello` captures the second configured seed
while two loopback sockets observe actual UDP. A BFT request reaches the first seed
without creating rows in the selected capture. A separate Base request reaches the
second seed and produces the expected selection, request, queue and handoff rows.
The isolated request window establishes endpoint attribution in this fixture.

In this synthetic example, the first selection after the loss still uses the previous
snapshot. The next selection sees the loss and requests a dial.

```text
10.000000000 Disconnected
10.100000000 Selection 1 0
10.200000000 Selection 0 1
10.201000000 BaseRequested
10.202000000 Queued
10.203000000 HandedOff
```

[NodeTrace.tla](traces/NodeTrace.tla) checks that selection ran, that each decision agrees with its
input, and that each positive decision reaches the base transport before the next decision
or shutdown. BFT submissions alone cannot satisfy this obligation. A handoff needs a queue
entry. The checker also verifies that loss and authentication alternate.

`HandoffDeadline` is a separate 90-second diagnostic from observed loss to command acceptance
and between acceptances until authentication. STP can coalesce commands or initiate its own
recovery. Passing or failing this diagnostic alone cannot settle NET-S001. The node reports
authentication without inferring who initiated it.

The production-observer loopback test checks seed selection, the returned session, closure
and redial suppression with capture on, off and after a failed open. A separate writer
test injects an I/O error after the queue row. The checker rejects that prefix and an
unterminated `End` row. The transport contract test checks that a lost recorder receiver
does not alter command acceptance or session visibility under a full control ring.

For the two-node default-policy fixture, run `traces/run_regtest.py` with
`--verified-blocks --default-policy --seed-probe-mode on`. Pass its
`seed-probe-blocks.json` to the `off` and `open-failure` runs with
`--seed-probe-blocks` to replay the exact source workload. The receiver's RPC must
return the same block bytes before and after restart. Run the checker on each
enabled boot's trace.

## Capture and replay a loopback packet trace

Use Python 3 and `tlc` on your path. On Nix, the `tlaplus` package supplies TLC.
Run the following from `zebra-crosslink/`. The [loopback test][wire] needs IPv6 loopback.
The `grep` command should show two fresh handshakes.

```sh
export SEED_TRACE="$PWD/target/seed-reconnect.trace"
cargo test --locked -p peer-networking --test seed_reconnect -- \
  --ignored --exact silent_seed_receives_fresh_handshakes_within_deadline
grep SendFresh "$SEED_TRACE"
python3 peer-networking/formal/seed_networking/traces/check_trace.py "$SEED_TRACE"
```

The separate two-seed test sets pending and outbound limits to one. A silent
loopback socket must receive the initial handshake. After the place reopens,
the second seed must establish a real session and deliver a decodable base
HELLO to the client. This checks application delivery on loopback only.
It makes no claim about public group limits, BFT evidence or deadlines in
other schedules.

The single-seed packet test establishes a real session, replaces the seed with a silent UDP receiver and requests
a local drop. It records each dial request and distinguishes the first two client hellos by
their bytes. STP 7 retransmits a saved hello verbatim. If the test times out waiting for a
fresh hello, it writes an `End` row before failing so TLC can check the period of silence.

[check_trace.py](traces/check_trace.py) validates the file format, translates rows to TLA+ records
in a temporary directory and returns TLC's exit code. TLC checks one state per row. On failure,
`row` is the line number of the offending observation and `age` is the clock just before it.
The clock is either off (`<<>>`) or a pair of whole seconds and remaining nanoseconds.

### Loopback trace format

Each line contains monotonic seconds since the first loss, a decimal point, nine digits of
nanoseconds, one space and an event name. Timestamps can tie and must never go backwards.
This synthetic trace passes exactly at the limit.

```text
0.000000000 Disconnected
0.002000000 DialRequested
1.250000000 SendFresh
4.000000000 Retransmitted
91.250000000 End
```

Changing the last digit to 1 makes TLC report a violation. The retransmission at four seconds
leaves the start time at 1.25 seconds. The same rule applies to `DialFailed` and `DialRequested`.
`InboundAuthenticated` or `OutboundAuthenticated` turns the clock off. Another `Disconnected`
can then start a new episode. The final `End` is mandatory, including for a silent peer.

Run the [regression cases](traces/test_trace.py) from `traces/` with
`python3 -B -m unittest -v test_trace`. These include synthetic authentication, a second loss,
late sends, silent intervals and malformed inputs.

### What a loopback pass establishes

TLC checks NET-S001 up to the final timestamp. It trusts the event labels. The loopback test
measures receipt as a proxy for sending, including local scheduling delay. It drives the real
peer manager and shared transport with a test loop. This leaves the full Zebra scheduler,
Tenderlink's concurrent use of the transport and eventual recovery outside this trace check.

### Real-node ledger and controller check

Run the existing runner with `--verified-blocks --binary /absolute/path/zebrad
--output /tmp/NEW`. It pins the executable and runs two real nodes in a fresh,
verified rootless network namespace. Addresses 45.1.1.1 and 45.2.1.1 are aliases
inside that namespace. `state.network_bind_ip` selects the existing Linux STP bind
API; omitting it preserves the wildcard listener. Explicit binding is rejected on
unsupported platforms. No STP protocol or crate changes are needed.

The source mines three blocks before receiver startup. The receiver must match
its height, best hash and serialized block through real ledger RPCs, without
submission or shared database state. Then the receiver stops, two further blocks
are mined and its restart must catch up. Each boot also needs a fresh local
controller contribution for the exact source identity and address group. The
snapshot's wall age and stored request age share one observation budget. A new
report directory is required after restart. Missing, stale, duplicate or zero
credit cannot pass. Run `python3 -B -m unittest test_regtest -v` from `traces/`
for these capture controls.

Both phases passed at heights 3 and 5. This observes ledger delivery alongside
current-session useful credit; it does not identify which committed hash supplied
that credit. The public-classified aliases are isolated local fixtures, not WAN
or independent providers. Two nodes do not establish all class floors, diverse
isolation recovery or default rollout readiness.

Separately, the existing real-STP runtime tests pass delayed host callbacks, each
of four missing-validator positions and a 20-height certificate-backed mock chain
in each payload mode. A debug-build functional `benchmarks/perf.py` case completed
ten measured heights with 25±5ms delay and 1% loss in a private netns. Mock host
acceptance is distinct from ledger validation. No production performance or
universal delivery bound follows from these observations.

[probe]: ../../../network-trace/src/testing.rs
[contracts]: ../../../../tenderlink/src/transport/trace_contract.rs
[recorder]: ../../../network-trace/src/lib.rs
[sync]: ../../../zebra-state/src/new_network.rs
[manager]: ../../src/discovery.rs
[runtime]: ../../../../tenderlink/src/engine/runtime.rs
[transport]: ../../../../tenderlink/src/transport.rs
[wire]: ../../tests/seed_reconnect.rs

## Discovery functional policy checks

Run `python3 -B discovery/check_policy.py` from `seed_networking`. This is a
small exhaustive Python reference check, separate from the existing seed
deadline TLA+ models. It makes no network connections and modifies no node.
It is neither a refinement proof nor a measurement of production recovery.

### Inventory of `src/discovery.rs`

| Surface | Actual behavior in this module | Desired policy checked separately |
| --- | --- | --- |
| Selection | Samples one representative per recent bucket, filters live identities, prefers an unheld address group, then selects up to two; the second contested request alternates between recent and alleged candidates | Sampled candidates respect live exclusion, cap, and first unheld group preference |
| Diversity | Recent buckets use prefix and selector; alleged buckets use sender prefix and selector; recent table gets first choice | Group and source controls are separate model parameters; different groups alone imply no ownership guarantee |
| Ongoing discovery | `select_peers`, `gossip`, and seed reconnect are callable operations; this module supplies no scheduler guarantee | A service round continues querying even with existing records |
| Records | `new` creates empty recent, alleged and pending maps; recent entries expire after ten minutes; seeds are separately configured | Records and provenance survive restart, transient failures reset |
| Provenance | Alleged entries retain a relay connection key in a sender bucket; recent entries retain reception time and a failure field | Model stores identity/source pairs, without treating them as live connection evidence |
| Reputation | `failure_count` is marked TODO; `mark_recent` sets it to zero | Failed service rounds increment a transient observation counter; no scoring or trust inference is claimed |
| Isolation/recovery | This module contains no isolation detector or bounded independent-source recovery mechanism | A bounded quiet interval triggers a diagnostic; bounded independent public service restores independent evidence |

### Production selection and origin

Run `cargo test --locked -p peer-networking --lib selection_checks` from Zebra.
[The relation](discovery/selection.rs) accepts a dial sequence only if some
one-per-bucket sample explains the whole sequence, including the next
turn, live-key filtering and group preference in each table. Rust draws
one sample for each of 2,048 four-key snapshots in both turn states
(4,096 comparisons).
The tests include overlapping prefixes, bucket collisions and a live peer
outside the tables. They check that earlier requests survive, and that only
a recent offer can earn a one-use marker before 30 seconds only with supplied
accepted-admission evidence.
The existing expiry test checks its removal at 30 seconds. Controls reject
truncated, duplicate, live, foreign, reordered and over-capacity outputs.
Bucket assignment and randomness quality are outside this comparison.

The retained-record relation `durable_permits` independently checks source
scarcity within each age tier after live and local-unavailable exclusions,
then preferred-age and new-group ordering. Its Rust comparison covers 2,592
selections before and after real checkpoint save/load, including 1,458 nonempty
outputs. Empty/incomplete and wrong-priority controls must fail. Its scope is
one retained endpoint per identity; mixed gossip, alternate endpoints and
arbitrary churn retain separate regressions and no general fairness claim.

Five preservation tests lock down secret-dependent prefix bucketing under
key/port churn, 128-entry oldest eviction and refresh, exact ten-minute expiry,
a 16,384-prefix flood within 2,048 buckets, sender-prefix flood limits and
encoded gossip remaining hearsay. The historical sender threshold still
retains 63 entries; this work changes no budget or prefix policy.

A real-STP cross-layer test passes authentication and accepted-command evidence
through discovery into the actual relay gate. Controlled heights expose the
request-only false-priority case. These are transport/attribution observations
with supplied reports, not ledger validation or consensus-delivery evidence.

The isolated public-record test receives an address list over real STP from an
authenticated advertiser and checks the exact candidate dial. The candidate
sends the same address list from its own session. Its checkpoint record retains
the first advertiser as the original source and appears only after candidate
authentication. The reopened checkpoint supplies the same exact endpoint, and
a new session delivers a decoded HELLO. The offer earns credit once on the
outbound run. The inbound run, a different port and the historical session hash
cannot spend the offer. The test joins the transport's received sender and
session to the production discovery decoder and checkpoint code.

From `zebra-crosslink/`, run the ignored test on public-classified loopback
aliases inside a fresh Linux network namespace:

```sh
P110_PARENT_NETNS=$(readlink /proc/self/ns/net) unshare --user --map-root-user --net -- sh -c '
  ip link set lo up &&
  ip address add 45.1.1.1/32 dev lo &&
  ip address add 45.2.1.1/32 dev lo &&
  cargo test --locked --offline -p peer-networking --lib -- --ignored --exact \
    discovery::tests::reopened_public_record_credits_only_its_fresh_outbound_session
'
```

Another 64 snapshots compare expiry and reconstruction. Recent entries
survive exactly ten minutes, then expire. Alleged entries lack that timer.
Reconstruction retains supplied seeds only. On 24 seed order/live-set
combinations two successive calls append the same disconnected subsequence,
including any duplicates supplied to the manager. The [shared transport](../../../../formal/consensus/admission/README.md#configured-requests-and-grants)
rotates configured requests later, at local reservation time.

[Zebra's loop](../../../zebra-state/src/new_network.rs) requests seed
reconnects every pass, checks selection every 6 seconds and gossip every
2.5 seconds, resetting each deadline from the current clock after work.
Loop delay adds to those intervals. Selected origin for the reported-tip median
requires the full recent endpoint and current accepted-outbound provenance.
An alleged dial does not earn that marker. Neither the marker nor a fresh
prefix proves ownership.

The Python selection check abstracts one table after bucket sampling. It does not claim
every stored new group is sampled, a global first preference across recent and
alleged tables, group uniqueness of both dials, or independent-source selection
in Rust. No changes to these implementation behaviors are proposed here.

### Assumptions and composition

Only public internet candidates are usable in the desired model. The `public`
flag is an explicit environment input, not a tested IP classification routine.
Controlled source IDs and controlled group IDs are independently parameterized.
The model uses these labels for functional eligibility; it discovers no real
operator ownership or adversarial resource bounds.

A successful recovery case requires either a configured honest seed that
provides an independent public endpoint or eventual independent public source
service. An honest seed's existence alone does not imply that its endpoint is
available, delivered, selected, authenticated or independent of current groups.
One service round abstracts all those bounded local and transport steps. After
the environment stabilizes, the checked bound is three service rounds when an
independent endpoint is actually served within those rounds. There may be an
arbitrary unavailable prefix; the enumerated prefixes are zero to two rounds.
The quiet diagnostic appears after two unsuccessful independent-evidence rounds.
Thus diagnosis followed by such a service window composes to at most five rounds,
conditional on the service assumption. These are reference parameters, not
seconds, Rust deadlines, or unconditional public internet guarantees.

Restart retains desired durable observations, clears live evidence and resets
the quiet timer. The bound starts again after restart; unrestricted recurring
restarts invalidate a wall-clock recovery bound. Permanently unavailable sources
permit a quiet diagnostic but no recovery conclusion. A quiet diagnostic is not
proof of malicious isolation: normal outages have the same observable outcome.

Negative controls disable the detector, stop querying once records exist,
discard durable records on restart, and withhold source availability. The suite
asserts that the corresponding desired conclusions are absent. Private candidates
also fail the independent public evidence condition. None is a vulnerability
reproduction or a trace against an implementation.

The separate composition check follows [Recovery.lean](../../../../formal/consensus/admission/Recovery.lean)
from offer through request, local admission, transport acceptance,
authentication, queue admission, selection, completion and verification.
It binds peer and attempt throughout, session from authentication and
record from queue entry. It rejects truncation, omission, duplicate endings,
mixed identities, reversing time and missed stage bounds. The 2,304 synthetic
cases vary eight stage gaps and the failed prefix length. With
one failed prefix and a successful retry, each stage taking at most its
given gap including retry waits, twice the sum of gaps suffices. This
arithmetic assumes bounded success and says nothing about STP internals.

The single-identity reputation check varies five observations and lifetimes
of one through three turns. Transient availability costs decay or reset.
Only independent evidence starts a durable penalty, which expires according
to elapsed turns even through restart. Attribution, durable storage, bounded
record replacement, scoring and operational recovery budgets remain open.

[The record model](discovery/policy_model.py) bounds observations by
(identity, source), including provenance in the storage budget. Its
100,842 five-event histories vary capacity, expiry, refresh, restart and
ineligible observations. Restart preserves absolute expiry. Controls disable
expiry, capacity, source retention or clock retention. Admission is an input.
Full stores decline new observations in this experiment. Replacement and
the policy for selecting sources remain open. These durable records are a
policy experiment separate from Zebra's in-memory ten-minute table.

### Diagnostic cooldown

The separate `Monitor` experiment observes fresh independently verified
responses each interval. After a quiet threshold it requests extra discovery
at most once per spacing interval while quiet. Ordinary discovery continues.
It leaves elevated mode after consecutive confirmations even if the chain
tip has not moved. A quiet signal changes neither voting nor peer penalties.
The checker compares 3,072 eight-interval histories against suffix conditions,
including continuous outages and a control that bypasses cooldown. No Rust
detector, numeric policy or authentication guarantee follows from this model.

For the general [conditional composition proof](../../../../formal/consensus/admission/Recovery.lean),
an available source alone supplies no admission, accepted dial or verified
message. The monitor consumes evidence after verification. It cannot
establish its own input premise.

### Repeated gossip correspondence

`selection_checks::ongoing_gossip_supply_requires_fresh_recent_input` passes
real `PeerManager::gossip` packets through `receive_discovery` over four
rounds. A second recent address reaches a receiver that already has records.
The receiver keeps the relay key, samples one alleged candidate from its
sender bucket and grants no selected-origin marker. Expiring the source's
recent records is a negative control: its next packet is empty, while the
receiver's alleged records remain. Reconstructing both managers is a second
control: no advertised records or dials survive. These observations check
callable supply and in-memory provenance, without establishing scheduling,
authentication, independent ownership or isolation detection.

### Relay tip reports and independent evidence

Zebra's sync loop calls selection and gossip when due, scheduling the next
call 6 seconds and 2.5 seconds later respectively. These are minimum
intervals between calls. A stalled loop provides no upper bound. Selection
retains the full endpoint, identity and offer time. A current packet earns
selected origin only when STP accepted a connect command for that endpoint,
its original local admission followed the offer, and the first authenticated
epoch still matches. Unsent queues, inbound-only associations, old accepted
attempts and routing aliases cannot supply that evidence. The claim expires
after 30 seconds and is consumed once; it is never restored from disk.
Same-endpoint reoffers preserve the first choice time within that window.
Handshake replacement clears origin and pending selection before packets.

The transport records command acceptance separately from connection grace.
A queued-but-unsent request can make the legacy direction flag look outbound;
that flag and the later Connected timestamp are therefore insufficient. The
same bounded provenance feeds both the relay-origin check and the recovery
controller. It proves neither socket transmission, wire initiation, a specific
consumer's causality, useful delivery nor independent ownership. Automatic
reconnects without fresh accepted provenance receive no new selection credit.
The [relay gate](../../../zebra-state/src/new_network/relay_tip.rs) receives
only origin and reported height; its lower-median rule is unchanged.

The session comparison in `selection.rs` covers 6,561 pairs of four-key
snapshots with absence and two handshake labels. The previous key-only
rule differs on 5,832 individual key observations. Unobserved transitions
and asynchronous work outside these peer maps remain separate obligations.

The gate uses the lower median of nonzero reported heights from selected
peers, falling back to all nonzero reports if no selected peer reports.
Without reports the median is zero. Relay can therefore be enabled with no
peers when BFT catch-up is inactive. A single selected report can also
outweigh many unsolicited reports. Neither outcome measures independent
connectivity, verified chain freshness or suitability to vote.

From this directory, run
`rustc --edition=2021 --test discovery/relay_tip.rs -o /tmp/relay-tip && /tmp/relay-tip`.
The rank predicate compares 32,768 inputs with the production function.
Ignoring selection and using the upper median each change outcomes.
Inputs supply origin and height directly. The test excludes packet parsing,
the peer map lifecycle and transaction delivery.

The same test binary checks `block_observation.rs` on 2,160 combinations
of sessions, outcome and age. Zebra's aggregate `recent_block_sessions`
counts currently observed sessions whose block committed after verification
and whose first local request was less than 20 seconds ago. Request,
completion and commit must have the same observed handshake. Retries
cannot refresh the clock. Synthetic requests, preexisting partial data,
trusted submissions and duplicate commits earn no credit. The comparison
tests the predicate, excluding the real verifier and commit path.

An old response could match a new slot for the same block. No wire request
identifier proves causality. This rolling diagnostic cannot supply the three
independent witnesses in a recovery window. A healthy node at the tip may
need no new blocks.

### Repeated selection and reputation

`contested_passes_give_three_recent_requests_and_one_gossip_request`
checks 32 consecutive passes. With two distinct eligible recent buckets
and a gossip candidate, the first pass requests both recent addresses.
The second requests one recent and one gossip address. A pass without
competition preserves the turn. Restart begins with recent priority.
With zero or one recent bucket the advertised peer gets a request every
pass. Only recent requests earn a selection marker. Entries timestamped at zero
remain recent at 600 seconds and expire one nanosecond later. This checks
request selection only. In particular a recent request need not produce a
new connection or even a new reservation.

The proposed `explore` rule in [policy_model.py](discovery/policy_model.py)
rotates the first request among available sources. Spare requests prefer
unrepresented groups and then lower transient costs. In 384 histories a
continuously represented source gets a first request within three selections
despite two intermittent alternatives and high prior cost. Resetting the
cursor can exclude it indefinitely. Independent control, opportunities
inside a source bucket and admission after selection are separate premises.
The policy is not enabled in Zebra.

Run `python3 -B discovery/check_reputation.py` here. It compiles the
[transaction relay](../../../zebra-state/src/new_network/tx_relay_state.rs)
counter methods and compares 705,894 observations against elapsed-time
histories. Misses affect request order and halve every 300 seconds.
Strikes pause transaction requests for 1 to 64 seconds, doubling on
repetition. The next strike after 600 quiet seconds starts again at one
second. Relay code distinguishes oversize deliveries and state-independent
invalid verdicts from unanswered requests. The projection supplies counter
events directly and reconstructs the counters to simulate losing peer
state. It does not check attribution, bridge verdicts or persistence.

Discovery's recent failure field remains separate. The proposed durable
record model retains an address label, group, source, last authenticated
success and expiry. Moving an identity changes only the authenticated
source observation. Restart and unverified updates cannot refresh it.
Neither transaction relay penalties nor the volatile discovery tables
implement that durable policy.

### Sharing the two extra requests

Run `cargo test --locked --offline -p peer-networking --features seed-simulation --test seed_scenarios discovery_requests`
from Zebra. Over ten six-second passes with one configured seed and two
recent buckets, the selector requests the gossip address five times.
With four pending and outbound places, the simulated endpoint accepts four
distinct commands, including that address. Before alternation, it accepted
only three. With one recent bucket, the gossip peer is offered ten
times but obtains no grant when only two places exist. A fourth place
allows its handoff. No terminal events occur and the pump never sends.

The policy checker compares 19,683 four-pass histories after sampling and
live-key exclusion. With two eligible recent representatives and at least
one alleged representative, recent priority gives both requests to recents,
alternation shares one on every second contested pass, and an even split
shares one on every contested pass. Zebra implements alternation.
Other passes use available candidates
without consuming an owed turn. These are table-level choices. None
guarantees sampling a particular address, admission or authentic delivery.

[Rotation.lean](../../../../formal/consensus/admission/Rotation.lean) proves
`tableBalance` over arbitrary pass histories. Two contested passes give
one gossip request even with intervening noncontests. Resetting the cursor
between contests can invalidate the bound. This assumes the same manager,
a two-request budget and the post-sampling eligibility used by the model.

The separate simulation `recovery_claim_is_shared_across_both_consumers`
checks eight combinations of consumer order, queue pressure and opt-in
recovery. Both consumers see the same protected place after expiry. A
queued ordinary request can be withdrawn. A handed-off command remains
untouched. Trace counts must match the simulated endpoint. These checks
do not run the STP pump.

## Four protected places and a 90-second deadline

The joint_32 simulation in `tests/seed_scenarios.rs` holds eight ordinary and
16 finalizer addresses plus one trial place out of 32. Pending limits are
32 or 256. Both consumers run every g seconds. Silent dials release locally
after T = 60 seconds or get an injected terminal event at 30 seconds.
The latter models churn, with no guarantee STP supplies such an event.

With K available places, n persistent seeds and synchronized service,
a wave takes W = g × ceil(T / g). The largest recurring handoff gap in
these runs is ceil(n / K) × W. The first round needs one fewer wave plus
the initial wait for already-started loans. Unsent loans return immediately.
Of 160 schedules, 84 meet both handoff limits and 76 miss at least one.
These counts describe the matrix, not a probability.

At g = 1, 3 or 30 and T = 60, four places under pressure serve four
seeds per minute. Five can wait 120 seconds between turns. Even with
three spare flexible places, eight can wait 120 seconds. At g = 46 one
wave takes 92 seconds. A blocked endpoint can independently delay service.
A packet bound also needs finite dispatch and observation margins.

In a separate loopback run with seven outbound places (one ordinary, one
advertised finalizer, four seeds and one trial), five silent UDP listeners
each saw two distinct hellos. The fifth first arrived at 30.013 seconds.
The largest repeat gap was about 60.01 seconds, excluding 96 duplicate
packets. This sample neither bounds STP release time nor measures delivery
on the public internet. In a second run at 32 outbound and 256 pending,
11 ordinary and 16 finalizer-eligible addresses stayed connected while
five silent sockets shared four places. All five received two fresh hellos
within 61 seconds. Loopback bypasses public group limits. Advertised
finalizer status is a test input. The 90-second property remains open.

The default node policy checks the conditional target for public configured
seeds unless `seed_deadline_best_effort = true`. Private and localhost seeds
remain accepted with a warning that they lie outside public-internet guarantees.
Mixed configurations count **all** configured seeds in capacity and conservative
timing checks; private competitors do not supply free public capacity. Explicit
best effort retains shared rotation and never bypasses structural minima.
With five public seeds at 32 outbound, raise `seed_reservation_cap` to five.
Eight protected seeds require at least 40 outbound and pending places with
current shares and shared rotation, because 36 leaves no genuine shared place.
Physical overlap is counted once; proved finalizer service is credited separately.

Startup includes the nominal 60-second started-dial allowance and possible
20-second late-connection grace, configured loan retention and recall pacing.
Shared defaults are 30-second leases, a declared three-second service window,
20-second minimum establishment, one-second recall pacing and one release at
a time. Four seeds therefore have an 84-second conservative local allowance,
leaving at most six seconds for **aggregate** observation, native release,
service and fresh dispatch across all conditional release batches. Neither
configuration acceptance nor local expiry establishes this external bound.
`seed_service_and_dispatch_ms` can state a positive assumed budget; omission
reports the maximum compatible assumption. No public target is claimed for
private-only configurations. Continued eligibility and actual service remain
necessary. The Lean arithmetic and abstract rotation model retain their own
stated premises; they are not a Rust wall-clock refinement proof.

## Default public peer protections

Run the independent monitor comparison from this directory with

```sh
rustc --edition=2021 --test discovery/isolation_check.rs -o /tmp/isolation-check
/tmp/isolation-check
```

The comparison checks 32,768 observation histories and 4,096 response
histories. Three consecutive 20-second windows must each contain a
qualifying triple across three public groups and at least two sources.
Requests must originate in the same window. Identity, session binding,
independent selection and verified utility are caller obligations.
At most 64 identities contribute per window. Overflow can delay recovery.
Discovery targets are 6 seconds healthy, 3 in repair or degraded mode and
2 at maximum. Chain progress is separate. No vote or proposal gate follows.

The independent history projection in `discovery/durable.rs` compares
46,656 six-event histories against `records.rs` for one identity. It checks
expiry, first and recent provenance, recovery eligibility and escalating
penalties through restart. Timeouts have no punitive effect. Authentication
and attributable fault verification are inputs. This projection excludes
decay, multi-identity eviction and the file codec.

The library tests exercise `records.rs` with `record_file.rs` on a trusted
local filesystem. The bounded file stores authenticated successes and
attributable penalties. Restore requires current seed configuration and
a fresh group classification. A record cannot authenticate a new session.
`replacement.rs` rechecks protection and group counts before promotion,
with a 30-second trial and 60 seconds from promotion to the next trial.

Omitting `state.network_public_peer_policy` enables the protections. `true` or
an empty table also selects defaults; a table overrides settings. Explicit
`false` selects legacy rollback and survives a TOML save/reload. The default split at
32 outbound is 8 ordinary, 16 finalizers, up to 4 distinct seeds and the
remaining places flexible, including one trial. Pending capacity defaults
to 256. Each consumer splits its existing inbox count and byte limits
equally for protected passes, then shares slack. Ring visibility, consumer
polling and completion require separate service. Private addresses and
group exemptions are outside these recovery checks.

Zebra's `new_network/public_peers.rs` observes authenticated STP keys and
handshakes. A discovery offer needs the exact full endpoint and a current
accepted dial whose original local admission follows the offer, within 30
seconds. An outbound flag or connection timestamp alone cannot supply it. A known original source distinct from the peer
is required for recovery credit. Matching cannot establish dial causality
or independent ownership. Only fresh first requests committed through the
untrusted block verification path on that session count. An idle synced
node may have no such work, even with healthy peers. Three distinct keys
and groups form one topology signal. Too few sources and no fresh verified
block are separate warnings. Diagnostics report aggregate counts and
chain progress separately. A trial also needs a current replaceable donor.

Set `local_peer_diagnostics = true` only for local diagnosis. The node
reports a temporary directory containing the latest `sessions.txt` snapshot.
The snapshot lists transport identities, group, direction, selection,
trial status, commit count, timeouts and request age. It omits handshakes
and source identities. A busy writer may skip a report. Clean shutdown
removes the directory. After a crash it may need local cleanup.

The controller checkpoints every 30 seconds and at clean shutdown in
`cache_dir/public-peers/<network>/peers-v1`, inside the application chain
namespace. Ephemeral nodes use memory. A corrupt or initially unwritable derived
cache is preserved with an aggregate warning and fresh memory-only records;
no checkpoint writer or shutdown overwrite is retained on that fallback path.
Ledger and signing storage keep their existing failure rules.
A crash can lose recent changes. The ordinary outbound source target is
soft. Selection filters live, penalized and known locally unavailable identities
before bucket draws. This does not establish remote reachability or per-key fairness. The current misconduct input is an authenticated block fragment
extending beyond its own declared size. Interrupted progress or a timeout
breaks continuity for penalty decay. Neither is misconduct. These bounded
checks and local tests supply no general public-network proof.

Public transport experiments and the independent blackhole recorder are described
in the [admission guide](../../../../formal/consensus/admission/README.md#public-internet-transport-experiments).
They exercise three public regions, actual STP sessions and signed fixture responses.
The lease-disabled baseline can exclude a useful excess seed indefinitely.
Default shared rotation addresses that retained eligible-demand case. Test rosters
and HELLO challenges supply no production roster or consensus repair credit. The
real-node ledger check above separately exercises default controller wiring and
restart catchup. These observations do not prove their full composition under
WAN pressure, live roster churn or diversity trial promotion. The approved
default rollout retains those limits and a later timing/churn tuning pass.
