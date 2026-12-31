# Native fixed-target archive recovery

The two-node fixture checks one fixed target through ordinary authenticated
loopback STP. The donor first commits three signed decisions and reopens its
archive. The receiver loads the same PoW snapshots and proves its applied prefix
contains only genesis. The donor then starts its serving life and dials the
receiver. Native status, requests and responses bring the receiver to the exact
target. The receiver aborts, reopens that prefix and receives status over a
fresh session while the donor remains alive.

The donor uses a distinct, non-roster signing identity. Both test clocks advance
while waiting so ordinary heartbeat and retry timers run. The coordinator owns
all child lifetimes and retains separate logs, timings and traces for each.

## Evidence

`native_composition.py` compares the independently constructed fixture decisions
with actual fetched admissions and every applied and restored snapshot and
voting roster. Native packet observations contain a local session ordinal,
packet type, length and SHA-256 digest. Synthetic packets are excluded. Offers
identify submission to STP service; paired receipts identify actual returned
application bytes. The receiver's fresh status receipt is paired with a donor
offer on a new donor-local session.

The existing roster model checks the observed inputs. `HistoryReplay` checks
reconstruction after the received target has become locally durable. The native
transfer phase is checked through packet, admission and exact-prefix assertions.
The independent fixture uses the existing packet codec. Wire compatibility with
another implementation requires separate evidence.

Twelve reader controls cover incorrect targets and packets, absent offers or
receipts, stale or unpaired session attribution, reversed request/receive order,
substituted imports or synthetic delivery, and incomplete capture. Recorder
controls compare identical fixture bytes, passing instruction outcomes and
exact prefixes with feedback enabled, disabled and unable to open. Only the
enabled capture supplies packet receipt evidence.

## Commands

Run these from the repository root with Cargo and TLC available. Set
`FORMAL_CARGO_PROFILE` and `CARGO_TARGET_DIR` to reuse a local build when needed.

```sh
python -B formal/consensus/catchup/native_composition.py --output /fresh/capture
python -B formal/consensus/catchup/native_composition.py /existing/capture
python -B formal/consensus/catchup/native_composition.py --recording-controls --output /fresh/modes
python -B formal/tools/verify.py --property SYNC-S001 --tier all --strict
```

SYNC-S001 registers the native reconstruction check in its medium tier and
recorder controls in its extensive tier. Existing model, storage and restart
checks remain registered.

## Bounds

The target, network parameters and roster are fixed. Valid archive entries and
PoW snapshots are available, local synced writes work, and the receiver retains
its private signing records. The trace records one finite execution. Moving
targets, fair service under sustained load, continuous live-to-history ownership,
remote availability and recovery of lost private signing state remain open.

## One append after receiver recovery

`native_continuation.py` checks a separate five-lifetime fixture. The receiver
fetches decisions 1–3, aborts and restores that prefix. After a fresh connection,
the same donor process imports decision 4; the receiver requests and fetches it,
then aborts and restores the extended prefix. The original fixed-target fixture
and checker retain their existing scope.

The enabled capture must show the receiver's length-4 status actually received
on the new donor-local session before the donor's append. It also pairs a donor
status offered before the append with the receiver's receipt before its request;
that receipt is not ordered against the append across processes. A matching
height-4 request, donor receipt, independent SHA256 reply bytes, receiver receipt
and `Fetched` admission establish the second transfer. A third donor-local
session supplies length-5 status after the final receiver restart. No comparison
equates session numbers or ordinals from different processes. Peer and clock
barriers orchestrate the fixture independently of recording; they do not prove
packet delivery.

Every applied/restored snapshot identity is checked against the independent
five-decision manifest. Corresponding roster contexts are compared across nodes
and restarts, and the existing roster model replays their observed inputs.
The history model checks the two completed restorations and stops treating
the first restored prefix as fixed once decision 4 arrives. Reader controls
include late fresh status, premature requests/admissions, stale sessions,
incorrect bytes, substituted imports and wrong restored prefixes. Semantic
controls reject a changed restored identity or voting while suspended.

```sh
python -B formal/consensus/catchup/native_continuation.py --output /fresh/capture
python -B formal/consensus/catchup/native_continuation.py /existing/capture
python -B formal/consensus/catchup/native_continuation.py --recording-controls --output /fresh/modes
```

Recorder modes compare identical supplied fixture bytes, passing harness
outcomes and exact durable contexts. Only the enabled mode supplies native
receipt evidence. This finite one-append schedule does not establish general
moving-target catch-up, service fairness or continuous ownership handover.

## Native archive repair followed by a live round

The receiver fetches heights 1–3 from a reopened donor over native STP. The
coordinator closes the donor at height 3, then supplies one proposal and three
signed live precommits through the receiver's Tenderlink message handler.
The receiver admits height 4 from its engine in the same lifetime, aborts,
and reopens its database. The replay checks the admission source, height and
decision identity against the independently observed restored prefix. The
live messages in this fixture use synthetic peers. Only the archive uses a
native socket.

```sh
python3 -B formal/consensus/history/check.py --native-handover-only --output /fresh/capture
python3 -B formal/consensus/catchup/native_handover.py --capture /existing/capture
```

### Live frames over STP

The wire variant uses the same signed proposal and three precommits. A loopback
fixture peer establishes a fresh STP connection to the receiver, sends a
session-bound roster hello, and waits for the receiver's height-4, round-0
status. It then relays all four frames. Tenderlink records the session, length
and BLAKE3 digest of each frame returned by its native transport before adding
any synthetic inputs. The reader pairs these observations with the four fixture
dispatches, checks their order between the last fetched height and the engine
decision, and applies the same durable-prefix replay and fault controls.

The live peer uses scripted signatures and a single session. This case checks
delivery and admission at one boundary. Independent validators producing votes
and protocol progress under competing traffic require separate evidence.

```sh
python3 -B formal/consensus/catchup/native_handover.py --live-wire --output /fresh/capture
python3 -B formal/consensus/catchup/native_handover.py --live-wire --capture /existing/capture
python3 -B formal/consensus/catchup/native_handover.py --recording-controls --output /fresh/modes
python3 -B formal/consensus/catchup/native_handover.py --compare-recorders /existing/on /existing/off /existing/open-failure
```
