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
