# Verification evidence

The registered and standalone runners each retain a separate directory under
`runs/` for every invocation. Open its `results.json` for the tested revision, checked-input fingerprint,
dirty and stable flags, tier, elapsed times and relative log names. Trace and
fixture files are retained when the suite emits them. A directory without a
finished report is an interrupted or incomplete run. Failed runs remain available
for diagnosis. The existing `formal/reports/` files point tooling to the latest
reports.

Run artifacts can contain local test identities. The runner creates private run
directories, and Git ignores generated runs and imported archives. Review
artifacts before sharing them. Keep the Git revision, fingerprint and scope from
the original report when moving or publishing evidence.

## Historical archives

The local `archive/` contains the imported 27 and 28 December M1–M3 evidence
collections. Their own README files describe the captured scope and tested
revisions. They retain their original content. Absolute references may still
point to the originating checkout or build directory. Historical reports have
not been promoted to current verification results.

## Running checks

From a clean checkout, run affected suites or force a batch in a chosen scope.

```sh
python3 -B formal/tools/plan_reruns.py --run --property P-121
python3 -B formal/tools/plan_reruns.py --full --property P-121
```

Omit `--property` to consider every registered suite. Repeat it to define a
larger batch. P-121 and FC-S018 use fingerprints of the complete tracked source
tree except the other suite's explicitly listed private TLC files. Shared and
unclassified changes enter both fingerprints. Other suites retain the shared
fingerprint. Use `--exact-revision` to require evidence from the current commit.


## P-121 scenario family

The parent-certificate adapter runs eight existing Rust fixtures across seven
declared families. Each varies one fault against a valid candidate and exercises
parent evidence arrival. The adapter checks the harness and feedback separately,
replays projected rows in TLC and applies representative trace and model faults.
Each registered family shares this adapter, and the full family can run or replay
independently.

```sh
python3 -B formal/consensus/tfc_validation/check.py --parent-family all --output /tmp/p121-captures
python3 -B formal/consensus/tfc_validation/check.py --parent-family all --capture /tmp/p121-captures
```

Use a fresh output directory per capture. Replay evaluates the retained observations
with the current reader and model. It makes no new observation of the Rust node.

## Wallet notification family

The one- and two-publication block and transaction cases and the mined-height
reorganisation case share a capture and replay adapter. It verifies HTTP
observations alongside wallet reads and durable publication, and challenges the
reader and model with representative faults. Run the family or replay a
registered FC-S018 run directory.

```sh
python3 -B formal/consensus/wallet/notification.py --family all --output /tmp/wallet-captures
python3 -B formal/consensus/wallet/notification.py --family all --capture /tmp/wallet-captures
```
