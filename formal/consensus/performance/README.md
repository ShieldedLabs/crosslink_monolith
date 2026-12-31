# Local measurement ingestion

Run from this directory with Python 3 and the standard library:

```sh
python3 -B -m unittest discover -s . -p 'test_*.py' -v
python3 -B measure.py synthetic.jsonl
```

## Actual local *checker* resources, separate from toy event times

From the repository root on Linux, run the fixed offline command:

```sh
python3 -B formal/consensus/performance/local_wallet_resources.py
```

It prints JSON to stdout; **do not commit the output**. This command runs only
`formal/consensus/wallet_views/trace_check.py` on the reviewed, hand-authored
`formal/consensus/wallet_views/authored_calls.jsonl`. It pins **both** the
reviewed input's and checker's SHA-256 and refuses changed bytes (including
extra lines) pending review; it never accepts a path, a shell command, a live
node, network input or private traces. Each
fresh isolated child reads/parses seven call-window rows and calls the actual
WL1/2 `check_trace` function 4,096 times (28,672 checked responses). Two
identical fresh-process warmups precede five measured fresh-process repeats;
warmups are reported but excluded from the descriptive medians.

`elapsed_monotonic_ns` measures `time.monotonic_ns` across the repeated checker
calls **inside** each child. `cpu_process_ns` measures `time.process_time_ns`
across the same calls. The Linux `ru_maxrss` high-water mark is reported in
KiB for the **whole child process**, including interpreter startup, import
and one-time fixture parsing; it is not the checker's incremental heap.
Elapsed/CPU exclude startup, fixture parsing, subprocess scheduling and
JSON output; no input decoding or wallet/node service is timed. The report
records the repository HEAD, SHA-256 of checker, pinned fixture and this
measurement script, Python build/version/executable/flags, platform, exact
workload and individual warmup/repeat samples. The script also rejects
checker, harness or Git HEAD changes during measurement. Source hashes
identify files; they do not establish checker correctness or trace
authenticity. GC, OS page cache, contention and CPU frequency remain
uncontrolled; the median is
**descriptive**, not a confidence bound. This is a resource observation of an
offline Python verification harness on synthetic input, **not** P-095–099
node latency, wallet responsiveness, network bandwidth, consensus service
capacity or production evidence. No result is fed into the toy `measure.py`
JSONL / `compare.py` path, and no throughput rate is computed.

## Event format for measure.py

Input is UTF-8 JSON Lines. All numeric input fields are unsigned 64-bit
integers (booleans do not count as integers); per-second rates and
across-run means are approximate floating-point summaries, never bounds.
The first record is `start` with integer `t_ns`,
boolean `synthetic`, and nonempty `source`; the last is `end` with a later
`t_ns`. Timestamps are nondecreasing nanoseconds on **one monotonic clock**.
Equal timestamps retain file order. The explicit start and end bound every
rate and censoring age. Each file represents one observation window. To
compare repeated runs, `start` additionally requires nonempty `run_id` and
`build`, nonnegative integer `repeat`, and a `workload` object with **exactly**
`roster_size`, `arrival_milli_per_s`, `outage_ns`,
`bandwidth_bytes_per_s`, `competing_milli_per_s` and
`starting_gap_blocks` (nonnegative integers; roster and bandwidth positive).
A partial set is rejected. Duplicate JSON keys, nonfinite numbers and
unrecognized event fields are rejected rather than silently discarded. This
helps catch accidental trace fields but is **not** a privacy audit: labels and
source text can themselves contain sensitive information. The workload
fields are declared **inputs**, not measured arrivals or verified network
service. `build` must identify the
actual tested artifact/configuration for observations; synthetic tests use
an explicit fixture-generator label. Legacy single-file ingestion may omit
all four fields, but cannot enter comparisons.

Transaction/work records have `type` in `submitted`, `notified`, `included`,
`reorged`, `finalized`, plus nonempty `id` and `t_ns`. Use opaque synthetic
IDs in fixtures. IDs are unique within a file; `included` may repeat only
following a `reorged` on the same ID. Submission precedes other stages,
inclusion precedes finality; `reorged` closes that inclusion attempt, not the
submission. Finality applies to the **current** inclusion only. Notification
can occur on either side of inclusion and is not a finality claim. The
submitted-to-included interval is to **first** inclusion; all inclusion
attempts enter included-to-finalized, with reorged attempts counted as
terminated rather than completed or outstanding.

Block observations are separate from transactions: `block_seen` carries a
unique opaque `id` and nonnegative `height`; `block_decided`, `block_fin`
(durable local fin) and `block_reorged` reference that ID. Different block
IDs may share a height on a fork. `block_fin` need not have a prior local
`block_decided` (for example, a verified recovery); fin without a decision
terminates the decision-wait interval. `block_reorged` terminates outstanding
intervals, and no later events for the old ID are accepted. Unseen blocks
cannot be inferred from this input. The `tip_gap` event carries `node` and
nonnegative `gap_blocks` measured externally at that instant; it is not
computed from observed block IDs. A single optional `halted` event marks a
reported safety halt, but does not ascribe a cause to outstanding work.

Unfinished intervals at `end` are right-censored with outstanding age, not
dropped or treated as zero-duration successes. Explicitly reorged work is
reported separately under `terminated_age_ns`. Backlogs count current
outstanding transaction inclusions, finalizations, block decisions and
block fin at end, their peak counts after each record, and age distributions
at end. These are different denominators: block counts can include forks,
not a canonical height range. Throughput is event count divided by the
**entire** observation window, including halts; repeated inclusions count
multiple events. A peak observed backlog or event rate is not a saturation
point or spare-capacity measurement.

Recovery records are optional `disconnected`, then `reconnected`,
`safe_voting`, and `converged`, at most once each. Disconnection may be outside
the window; if observed, its measured duration is distinct from the declared
workload `outage_ns`. Missing reconnection after disconnection is censored at
`end`. Both latter events require reconnection, but may occur in either
order: catch-up does not establish safe signing, nor vice versa. Missing
milestones after reconnection are right-censored at `end`, with outstanding
ages reported separately. An absent reconnection has no recovery denominator.
`converged` is an **externally validated** moving-tip milestone, not inferred
from a zero tip gap or from safe voting; the producer must specify its
criterion before claiming convergence. This format does not choose a
safe-voting or convergence policy.
A `resource` record has `node`, cumulative process `cpu_ns`, `rx_bytes`,
`tx_bytes`, and instantaneous `rss_bytes`, all nonnegative integers. Counters
must be monotone **per node** across the file: split restarted processes into
separate windows. Counter deltas and per-second rates span each node's first
and last samples, **not** necessarily the full observation window;
`window_coverage_fraction` exposes the sampled span. One sample has zero
delta and no rate. `rss_bytes_peak` is only the maximum **sampled** RSS.

`traffic` records have `node`, `direction` (`tx` or `rx`), `class` (nonempty
message-class label), `outcome` (`sent` for tx, `accepted`/`rejected`/
`duplicate` for rx), boolean `retry`, and nonnegative `wire_bytes` and
`payload_bytes` (payload <= wire). Each record represents one message;
retry and outcome are classifications provided by the observer, never
guessed from bytes. Grouped traffic and directional totals sum **observed**
per-node wire bytes; `traffic_by_node` and `traffic_by_class` retain
independent directional totals. Summing rx and tx double-counts
inter-validator traffic and lacks coverage guarantees without complete
instrumentation. Transport overhead is the observed difference between
wire and payload sizes, not an
estimated TCP/IP multiplier. Cumulative resource rx/tx counters and traffic
events are alternate scopes, **not** additive.

`operation` records have `node`, nonempty `name`, `outcome`
(`accepted`/`rejected`/`duplicate`), `cache` (`hit`/`miss`/`bypass`), positive
`count` and nonnegative **instrumented** operation `cpu_ns`. Each record
accounts for that many identical classified operations and their aggregate
measured CPU, not a CPU estimate per signature. Operation CPU can overlap
process CPU, and operation counts need independent coverage evidence before
claiming worst-case cost. Cache misses and rejected work are never silently
excluded from the grouped sums. `events` counts event records (not the
`operation.count` units); it excludes `start` and `end`.

The checked-in example is **synthetic**, hand-authored with toy IDs, arbitrary
small counters and no captured traffic, logs, identities or private traces;
its `synthetic: true` declaration is not a privacy check for other inputs.
The hand-authored stage and resource fixtures likewise test arithmetic only.
No suitable public local fixture in this checkout carries timestamped
Crosslink work and resource observations. These numbers are not Crosslink
observations or production estimates.

`python3 -B compare.py FILE.jsonl [FILE.jsonl ...]` reads only explicit local
files with run metadata; it rejects mixed synthetic/observed inputs, duplicate
run IDs and duplicate repeat IDs within one build/workload. It groups by
build and workload, records SHA-256 of each raw input for reproducibility,
and reports per-run and grouped rates, per-run stage medians, observed,
terminated and right-censored counts. `sample_stddev` is the descriptive
spread of **run-level** measurements, not a confidence interval, latency
bound or pooled event distribution. Absent recovery milestones do not become
zero-duration successes. Even `synthetic: false` means only unverified local
observations; it is not a production-evidence certificate. Do not commit raw
local observations without independent privacy, source and coverage review.
There is no agreed benchmark target, confidence model, service-rate guarantee
or steady-state production capacity claim.

## Reproducible toy matrix (not observations)

```sh
out="$(mktemp -d)"
python3 -B fixture_runs.py --out-dir "$out" --smoke
python3 -B compare.py "$out"/*.jsonl
# Omit --smoke for the full 64-workload x 2-repeat matrix (128 JSONL files).
```

Only the source generator and the small hand-authored toy fixtures are checked
in; generated JSONL and comparison reports belong in a disposable local
directory. The full matrix independently varies roster (3/7), declared
submission load (1/4 per second), declared outage (1/5 s), bandwidth
(200/800 bytes/s), competing load (0.5/2.5 per second) and starting gap
(2/8 blocks); each repeats twice. Input bytes and SHA-256 digests are
identical across invocations. Each toy file includes bounded stage events,
per-validator classified traffic, operation CPU, sparse process samples,
and distinct safe-voting/convergence outcomes including censored cases.
The formula in `fixture_runs.py` is arbitrary **test data construction**, not
a protocol or queuing simulation. Its bandwidth and load labels cannot be
used to estimate production capacity, saturation or recovery deadlines.

All backlog counts start empty at `start`; every work item must be introduced
inside the window. Preexisting work and partial event streams are not
supported, so this cannot establish sustained production capacity across an
arbitrary live-window cut. For a real local measurement, the operator would
need to predefine the observation clock, precise event boundaries and
convergence criteria, gather
public/authorized instrumented measurements with complete coverage and
reproducible artifact/configuration provenance, independently review privacy,
and repeat under controlled load, churn and loss. No such dataset is
included. Synthetic spread is not statistical or epistemic uncertainty.

## P-099 epoch accounting against MovingTarget (not a service guarantee)

From this directory:

```sh
python3 -B check_moving_target_epochs.py epochs/synthetic_restored.jsonl
python3 -B -m unittest -v test_check_moving_target_epochs.py
```

This is a **separate** JSONL contract from `measure.py` and the real offline
wallet-checker resource measurement above. No conversion of toy times into
node measurements is supported. The first record has exactly `type: start`,
monotonic-clock `t_ns`, boolean `synthetic`, nonempty `source`, `build` and
`run_id`, positive `expected_epochs`, and nonnegative `initial_tip`,
`initial_verified`, `initial_gap`, with `initial_gap = initial_tip -
initial_verified`. Every numbered `epoch` (1 through `expected_epochs`) has
strictly increasing `t_ns` at its **end boundary**. The final `end` record
must have that same final boundary time. All numeric inputs are unsigned
64-bit integers; no missing epoch may be silently skipped.

A complete epoch has `availability` (`available` or `unavailable`), plus
`arrivals`, `verified_increment`, `tip`, `verified` and `gap`. All counters
refer to **one coherent selected tip and independently checked verified
prefix**, not decision/vote counts or a stale checkpoint; an external
observer must justify that identity and classify full-epoch body/evidence
availability. The checker requires exact changes in the tip and verified
counters, `verified <= tip`, and the observed accounting identity
`gap_after = max(0, gap_before + arrivals - verified_increment)`.
`unavailable` is an explicit observer-supplied classification for an epoch
without checked service and requires a measured increment of zero. A zero
increment alone does **not** establish unavailable bodies or a capacity bound.
`available` similarly is an observer-supplied premise, not established by
these counters. Epoch boundaries and completeness must be defined before
collecting any real data; reorged tips, unverified work, counter resets,
missing intermediate epochs and mixed clocks are unsupported.

An epoch with `availability: censored` has only `type`, `epoch`, `t_ns` and
`availability`; its arrivals, completed service and gap after are **unknown**,
not zero. The first censored epoch retains only its known gap before; later
censored epochs have no known state. A complete epoch after a censored one
requires a **new run** with a new independently checked starting state. The
report keeps available, unavailable and censored counts separate, and sets
`gap_at_end` to null if any epoch was censored. Per-epoch
`observed_completed_service` is the actual verified-prefix increment, whereas
`service_capacity` is **always null**, particularly when `queue_drained` is
true: a drained queue hides how much more could have been verified.

The referenced `../moving_target/MovingTarget.tla` instead posits a fixed
`Service` in every epoch whose checked bodies and evidence are available,
zero checked service otherwise, with `verified' = min(newTip, verified +
checked)`. These fixtures are **hand-authored arithmetic schedules**, not
node observations or a proof of that premise. Tests read the existing cfgs:
continuous (`MovingTarget.cfg`: gap 1,0,0,0,0,0), two-epoch outage then
restoration (`MovingTargetRestored.cfg`: 3,4,3,2,1,0), equal arrivals/service
(`MovingTargetEqual.cfg`: gap 2 throughout), and insufficient service
(`MovingTargetSlow.cfg`: gap 3,4,5,6,7,8). A fifth synthetic example tests
right censoring. Toy `t_ns` values 0–6 are ordinal test boundaries, not
seconds or elapsed recovery measurements. Even if sampled completions exceed
sampled arrivals in one run, no minimum future service, maximum arrivals,
continuous availability, safe-voting readiness or moving-tip convergence
follows; phase 3's conditional premises remain unmeasured.
