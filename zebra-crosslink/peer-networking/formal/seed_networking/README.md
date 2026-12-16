# Reconnecting to one configured seed

When node A observes that it has lost its connection to seed B, A has **90 seconds to start a fresh
handshake**. Each start gives A another 90 seconds to start the next one. The obligation ends as
soon as A has a live, authenticated transport connection to B, regardless of who called whom. A
later disconnect starts a new episode.

The clock resets when A sends the first packet of a fresh handshake to B. Queueing a dial,
retransmitting a packet from an old handshake, or receiving an unauthenticated packet leaves the
clock running. A can recognize success before the application exchanges HELLO messages.

This requirement assumes A keeps running, B stays configured with the same identity and address, and
unrelated work leaves capacity for a dial. An outstanding attempt to B can hang forever. A must
still make its next attempt on time.

## Review the pass condition

Read **`NETS001(rows)` in [SeedDeadline.tla](spec/SeedDeadline.tla)**. The whole specification
fits in one file. The [registry](../../../../formal/properties.toml) names this statement and
its four definitions under `[property.human_review]`.

A row records an event and its time for one seed. Times are ordered pairs of seconds and
nanoseconds. The trace begins at observed loss and includes an explicit final `End` row.

1. `Starts` lists the events that open a new 90 s budget. `Stops` lists the two ways to
   authenticate. `MaxGap` gives the limit in seconds.
2. `NETS001` keeps those events and `End`. Look at each consecutive pair. After loss or
   a fresh send, the next mark must arrive on time. A duplicate loss cannot reset the clock.
   After authentication, any amount of time may pass before the next loss or `End`.
3. `OnTime` compares the timestamps. When their whole seconds differ by 90, the later
   nanosecond field must be no greater than the earlier one.

Try these cases by hand. Each starts with an observed loss at time zero.

| Events after loss | Result | Why |
| --- | --- | --- |
| Fresh packet at 80 s, observation ends at 91 s | Pass | The last gap is 11 s. |
| Retransmission at 80 s, observation ends at 91 s | Fail | The gap is 91 s. |
| Authenticated callback at 90 s, observation ends at 200 s | Pass | The clock stops on time. |
| Authenticated callback at 90.000000001 s, end at 200 s | Fail | The clock ran too long. |

## Review the correspondence

Use `[property.correspondence]` for this separate review. See the
[advisory suite](#advisory-suite) for setup, commands and measured runtimes.

- [Packet replay](traces/TraceValidation.tla) compares the reviewed `NETS001` statement
  with a [running clock](models/DeadlineClock.tla). TLC checks `SpecAgreement` at the end of
  the trace or at the first missed deadline. An early failure is compared against the prefix
  ending at the offending timestamp. `ValidEpisode` checks session order and `RetryDeadline`
  reports the first late row. A regression test deliberately resets the running clock on
  a dial request and checks that the formal statement catches the mistake.
- [The reference model](models/SeedReconnect.tla) explores a finite retry policy. It checks
  the running clock against `OnTime` in each reachable state. Matching a finite set of traces
  leaves equivalence between the clock and `NETS001` on arbitrary runs unproved.
- [Node replay](traces/NodeTrace.tla) checks decisions and command handoffs. Only the
  [loopback test][wire] observes packets. Its receive times approximate send times.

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

TLC 2.19 checked all 638 reachable states in the first run. In the second it reported a violation of
`RetryDeadline`. Here is that trace with repeated ticks condensed.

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

## Advisory suite

From the repository root, run `python3 -B formal/tools/verify.py`. The current runner executes
NET-S001 and related networking regressions. See the [runner guide](../../../../formal/README.md)
for the advisory exit status and where to find the results and logs.

Run `python3 -B formal/tools/verify.py --check-prerequisites` to check setup without starting
tests. All tiers require Python 3.11 or newer, a Git checkout, Cargo, rustc, TLC and IPv6 UDP
loopback. On Nix, `tlaplus` provides the tested TLC version (2.19). The medium and full runs
also require Linux rootless user and network namespaces, `ip` and `unshare`. The regtest never
falls back to the host network. Cargo resolves build dependencies during the run.

Each run stores its logs, scenario inputs and traces under `zebra-crosslink/target/formal-*/`.
The two-node test also generates local test identities there. The JSON records the toolchain,
revision, local changes, input digest and whether the environment supplied a RocksDB library
directory.

### Which checks to run

| Option | Checks |
| --- | --- |
| `--tier fast` | TLC, input generation, trace regressions, Rust tests and virtual schedules |
| `--tier medium` | Node builds, real loopback packets and a two-node regtest with TLC |
| `--tier extensive` | Generate fresh inputs, then run the baseline and each mutation |
| `--tier all` | Default. Run all groups serially and share one generated corpus. |

### First local measurements

On 2026-12-15 all 12 checks passed on the working tree based on `88d06a55`. The serial run
used Cargo 1.94.0, TLC 2.19, cached dependencies and a prebuilt RocksDB library.

| Group | Check | Seconds |
| --- | --- | ---: |
| Fast | Model checking and scenario generation | 3.28 |
| | Peer selection and trace contracts | 4.03 |
| | Transport and D28 runtime tests | 12.00 |
| | Trace validator regression tests | 10.60 |
| | 1,114 virtual scenarios | 0.92 |
| | TLC replay of ten named scenarios | 9.14 |
| Medium | Default node compile check | 8.40 |
| | Trace-enabled node build | 29.48 |
| | Loopback and production observers | 32.00 |
| | TLC replay of packets | 1.22 |
| | Two-node restart and TLC replay | 127.49 |
| Extensive | Unchanged baseline and four mutations | 19.54 |
| **Total** | **One full run** | **258.09** |

Repeating the fast group immediately took 26.58 s, down from 39.97 s. The two-node test
spent about 120 s waiting for disconnect detection. The mutation stage reused its own build
cache. An earlier run with an empty mutation cache took 44.31 s across five Cargo commands.
A clean build of the full suite remains unmeasured.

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
   shared D28 seed scheduler. The order of service alternates by second. Each unpaused
   second has a regular service pass, plus any explicitly scheduled service opportunities.
4. Also project the two TLC counterexamples and add [hand-written schedules](scenarios/Directed.tla)
   for exact deadlines, pauses, blocked dispatch, two losses and a callback while queued.

The [simulation](../../../../tenderlink/src/transport/simulation.rs) runs the real selection,
admission, coalescing, timeout and session code. It binds an ephemeral loopback endpoint and
leaves the pump stopped. The simulated control ring can accept or refuse a command. It keeps
an independent record of accepted addresses. No actual packet is sent. The scheduler uses
virtual seconds and the test labels trace rows with the step time. This covers serialized
service orderings, without running the entire concurrent D28 runtime.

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
`simulation/` next to `cases.json`. The production tracing feature does not enable simulation.

The [mutation list](mutations/cases.toml) names the edit, witness case and expected failure
for each deliberate bug. The [runner](mutations/run.py) first runs an unchanged baseline.
It applies each edit separately to a private copy and restores that copy between runs.
Ambiguous edits, build failures and unrelated panics are errors. A successful mutant test
means the bug survived. The isolated Cargo cache is under `zebra-crosslink/target/formal-mutations`.

## NET-S001 in Rust

[Zebra's sync loop][sync] calls [`PeerManager::reconnect_seeds`][manager] on each pass.
When active, [D28][runtime] also requests missing seeds once per second. Each caller uses its
last view of live STP sessions. Both consumers share one [transport hub][transport].

### From disconnect to the next handshake

1. A normal disconnect removes the session. An explicit drop by either consumer closes
   the shared session and backs off outbound requests for that key for one second, doubling
   up to 64 seconds after repeated drops. The peer can still call back during backoff.
2. After backoff and allow-list checks, the transport admits a dial if there is capacity
   and no session or attempt already holds the key. It queues a connect command. A full
   control ring delays handoff. The default 60-second local expiry starts at admission.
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
pump is paused. The D28 test observes requests through the transport's allow-list counter.
The discovery test checks suppression for a live session and resumption on disconnect.

## Does each Rust function emit the intended rows?

Run these tests from the repository root. The transport tests need IPv6 loopback.
They run during normal feature-enabled library tests. The filter selects just these seven.

```sh
cargo test --locked --manifest-path zebra-crosslink/Cargo.toml -p peer-networking \
  --features seed-trace --lib trace_contract
cargo test --locked --manifest-path tenderlink/Cargo.toml --features seed-trace --lib trace_contract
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
| [D28 Network::exchange][runtime] | One BFT request when due and none between deadlines. |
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

Build with the opt-in `seed-trace` Cargo feature. A default node excludes the [recorder][recorder]
and its hooks. Even in a tracing build, recording starts only when `SEED_TRACE` is set.
Run from `zebra-crosslink/` with Python 3 and `tlc` on your path.

```sh
cargo build --locked -p zebrad --features seed-trace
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

After the build above, run the [two-node regtest](traces/run_regtest.py) with Python 3.11+, Linux
user and network namespaces, `unshare`, `ip` and TLC. The run takes about two minutes.
It uses only isolated loopback and fresh state, and preserves the trace and logs under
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

Here is part of a real trace. The first pass after the loss still had the previous snapshot.

```text
121.212063293 Disconnected
121.296986715 Selection 1 0
121.397050598 Selection 0 1
121.397214836 BaseRequested
121.397244849 Queued
121.397259145 HandedOff
```

[NodeTrace.tla](traces/NodeTrace.tla) checks that selection ran, that each decision agrees with its
input, and that each positive decision reaches the base transport before the next decision
or shutdown. BFT submissions alone cannot satisfy this obligation. A handoff needs a queue
entry. The checker also verifies that loss and authentication alternate.

`HandoffDeadline` is a separate 90-second diagnostic from observed loss to command acceptance
and between acceptances until authentication. STP can coalesce commands or initiate its own
recovery. Passing or failing this diagnostic alone cannot settle NET-S001. The node reports
authentication without inferring who initiated it.

## Capture and replay a loopback packet trace

Use Python 3 and `tlc` on your path. On Nix, the `tlaplus` package supplies TLC.
Run the following from `zebra-crosslink/`. The [loopback test][wire] needs IPv6 loopback
and about 31 seconds. The second command should show two fresh handshakes.

```sh
export SEED_TRACE="$PWD/target/seed-reconnect.trace"
cargo test --locked -p peer-networking --features seed-trace --test seed_reconnect -- --ignored
grep SendFresh "$SEED_TRACE"
python3 peer-networking/formal/seed_networking/traces/check_trace.py "$SEED_TRACE"
```

The test establishes a real session, replaces the seed with a silent UDP receiver and requests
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
D28's concurrent use of the transport and eventual recovery outside this trace check.

[probe]: ../../../network-trace/src/testing.rs
[contracts]: ../../../../tenderlink/src/transport/trace_contract.rs
[recorder]: ../../../network-trace/src/lib.rs
[sync]: ../../../zebra-state/src/new_network.rs
[manager]: ../../src/discovery.rs
[runtime]: ../../../../tenderlink/src/d28/runtime.rs
[transport]: ../../../../tenderlink/src/transport.rs
[wire]: ../../tests/seed_reconnect.rs
